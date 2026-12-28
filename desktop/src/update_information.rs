//! Public version/changelog checks only. No verifier, asset or install authority.
use crate::update_discovery::{Candidate, Channel, Error};
use semver::Version;

type Authority = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

pub(crate) const fn supported() -> bool {
    cfg!(all(feature = "informational-update-check",
        any(windows, target_os = "linux", target_os = "macos")))
}

#[cfg(all(feature = "informational-update-check", any(windows, target_os = "linux", target_os = "macos")))]
mod transport {
    use super::{Authority, Candidate, Channel, Error, Version};
    use crate::update_discovery::{self, Request, Response, Scope};
    use reqwest::{header, Client};
    use std::{
        future::Future,
        sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc},
        time::{Duration, Instant},
    };
    use tokio::{runtime, sync::Notify};

    const BUDGET: Duration = Duration::from_secs(8);
    const ROOT_PATH: &str = "/repos/JediRhymeTrix/PresSense";
    static JOB_ACTIVE: AtomicBool = AtomicBool::new(false);

    struct Admission;
    impl Admission {
        fn take() -> Option<Self> {
            JOB_ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .ok().map(|_| Self)
        }
    }
    impl Drop for Admission {
        fn drop(&mut self) { JOB_ACTIVE.store(false, Ordering::Release); }
    }

    #[derive(Default)]
    struct Cancel {
        stop: AtomicBool,
        wake: Notify,
    }

    impl Cancel {
        fn request(&self) {
            self.stop.store(true, Ordering::Release);
            // A single owner worker waits; store a notification if it has not
            // yet reached the blocking point. No periodic wake or timer here.
            self.wake.notify_one();
        }

        async fn wait(&self) {
            loop {
                let notified = self.wake.notified();
                if self.stop.load(Ordering::Acquire) { return; }
                notified.await;
            }
        }
    }

    async fn guarded<T>(cancel: &Cancel, scope: &Scope<'_>,
        work: impl Future<Output = Result<T, Error>>) -> Result<T, Error>
    {
        scope.check()?;
        let result = tokio::select! { biased;
            _ = cancel.wait() => return Err(Error::Cancelled),
            _ = tokio::time::sleep_until(scope.deadline.into()) => return Err(Error::TimedOut),
            result = work => result,
        };
        scope.check()?;
        result
    }

    fn client(https_only: bool) -> Result<Client, Error> {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // This pure metadata path uses Rustls' classical TLS provider with
        // pinned WebPKI roots and has no signing or credential authority.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions().map_err(|_| Error::Transfer)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        // With default Reqwest features off there are no cookies, system
        // proxy, compression, native credentials or blocking resolver.
        Client::builder().https_only(https_only).no_proxy().referer(false)
            .redirect(reqwest::redirect::Policy::none()).retry(reqwest::retry::never())
            .hickory_dns(true).http1_only().pool_max_idle_per_host(1)
            .connect_timeout(Duration::from_secs(3))
            .user_agent("PresSense desktop release check")
            .tls_backend_preconfigured(tls)
            .build().map_err(|_| Error::Transfer)
    }

    #[cfg(any(test, target_os="macos",target_os="linux"))]
    mod acquire {
        use super::*;
        use std::{fs::File,io::{Seek,SeekFrom,Write}};
        use sha2::{Digest,Sha256};
        const MAX_ARCHIVE:u64=128*1024*1024;
        const MAX_SUMS:u64=16*1024;
        static ADMITTED:AtomicBool=AtomicBool::new(false);

        fn cdn(location:&str)->Option<url::Url>{
            if location.len()>4096 {return None;}
            let url=url::Url::parse(location).ok()?;
            (url.scheme()=="https" && url.host_str()==Some("release-assets.githubusercontent.com")
                && url.port().is_none() && url.username().is_empty() && url.password().is_none()
                && url.fragment().is_none() && url.path().starts_with("/github-production-release-asset/")
                && url.query().is_some()).then_some(url)
        }
        async fn response(client:&Client, exact:&str)->Result<reqwest::Response,Error>{
            let first=client.get(exact).header(header::ACCEPT_ENCODING,"identity").send().await.map_err(read_error)?;
            let reply=if matches!(first.status().as_u16(),301|302|303|307|308){
                let destination=singleton(first.headers(),header::LOCATION)?.and_then(cdn).ok_or(Error::BadResponse)?;
                client.get(destination).header(header::ACCEPT_ENCODING,"identity").send().await.map_err(read_error)?
            }else{first};
            if reply.status()!=reqwest::StatusCode::OK || singleton(reply.headers(),header::CONTENT_ENCODING)?
                .is_some_and(|s|!s.eq_ignore_ascii_case("identity")){return Err(Error::BadResponse);}
            Ok(reply)
        }
        pub(crate) struct Verified {
            pub file:File,
            pub size:u64,
            pub checksum:[u8;32],
        }
        async fn retrieve(candidate:Candidate,name:String,scope:&Scope<'_>)->Result<Verified,Error>{
            let size=candidate.manual_archive_size(&name).filter(|n|(1..=MAX_ARCHIVE).contains(n)).ok_or(Error::TooLarge)?;
            let sums=candidate.manual_checksum().ok_or(Error::BadResponse)?;
            let archive=candidate.manual_download(&name).ok_or(Error::BadResponse)?;
            let client=client(true)?;
            let mut sums=response(&client,&sums).await?;
            if sums.content_length().is_some_and(|n|n>MAX_SUMS){return Err(Error::TooLarge);}
            let mut metadata=Vec::new();
            while let Some(part)=sums.chunk().await.map_err(read_error)? {
                scope.check()?;
                if part.len() as u64>MAX_SUMS-metadata.len() as u64{return Err(Error::TooLarge);}
                metadata.extend_from_slice(&part);
            }
            let checksum=crate::app_update_view::manual_update::expected_hash(&metadata,&name).ok_or(Error::Malformed)?;
            let mut body=response(&client,&archive).await?;
            if body.content_length().is_some_and(|n|n!=size){return Err(Error::BadResponse);}
            let mut file=tempfile::tempfile().map_err(|_|Error::Transfer)?;
            let mut sha=Sha256::new();
            let mut seen=0;
            while let Some(part)=body.chunk().await.map_err(read_error)? {
                scope.check()?;
                if part.len() as u64>size-seen{return Err(Error::TooLarge);}
                seen+=part.len() as u64;
                sha.update(&part);file.write_all(&part).map_err(|_|Error::Transfer)?;
            }
            scope.check()?;
            if seen!=size||<[u8;32]>::from(sha.finalize())!=checksum{return Err(Error::BadResponse);}
            file.seek(SeekFrom::Start(0)).map_err(|_|Error::Transfer)?;
            Ok(Verified{file,size,checksum})
        }
        pub(crate) struct DownloadJob<T> {
            cancel:Arc<Cancel>,
            result:mpsc::Receiver<Result<T,Error>>,
            deadline:Instant,
        }
        impl<T:Send+'static> DownloadJob<T> {
            pub(crate) fn start(candidate:Candidate,name:String,
                extract:impl FnOnce(Verified,&dyn Fn()->bool)->Result<T,Error>+Send+'static,
                wake:impl FnOnce()+Send+'static)->Option<Self>{
                if ADMITTED.swap(true,Ordering::AcqRel){return None;}
                struct Release;
                impl Drop for Release {fn drop(&mut self){ADMITTED.store(false,Ordering::Release);}}
                let lease=Release;
                let cancel=Arc::new(Cancel::default());
                let worker=cancel.clone();
                let deadline=Instant::now()+Duration::from_secs(45);
                let (send,result)=mpsc::sync_channel(1);
                std::thread::Builder::new().name("PresSense download official archive".into()).spawn(move||{
                    let scope=Scope{stop:&worker.stop,deadline};
                    let outcome=runtime::Builder::new_current_thread().enable_all().build()
                        .map_err(|_|Error::Transfer)
                        .and_then(|runtime| runtime.block_on(guarded(&worker,&scope,retrieve(candidate,name,&scope))));
                    let live=||scope.check().is_ok();
                    let staged=outcome.and_then(|bytes| {
                        scope.check()?;
                        let stage=extract(bytes,&live)?;
                        scope.check()?;
                        Ok(stage)
                    });
                    drop(lease);
                    if send.send(staged).is_ok(){wake();}
                }).ok()?;
                Some(Self{cancel,result,deadline})
            }
            pub(crate) fn poll(&self)->Option<Result<T,Error>>{
                let result=match self.result.try_recv(){
                    Ok(value)=>value,
                    Err(mpsc::TryRecvError::Empty)=>return None,
                    Err(_)=>Err(Error::Transfer),
                };
                Some(Scope{stop:&self.cancel.stop,deadline:self.deadline}.check().and(result))
            }
        }
        impl<T> Drop for DownloadJob<T> {fn drop(&mut self){self.cancel.request();}}

        #[test]
        fn manual_cdn_is_exact_https_release_asset_scope(){
            let good="https://release-assets.githubusercontent.com/github-production-release-asset/123/test?sig=fake";
            assert!(cdn(good).is_some());
            for bad in [good.replace("https:","http:"),good.replace(".com/"," .com/"),
                good.replace("https://","https://name@"),good.replace("release-assets","objects"),
                good.replace("/github-production-release-asset/","/other/"),good.replace("?sig=fake","#frag")] {
                assert!(cdn(&bad).is_none());
            }
        }
    }
    #[cfg(any(target_os="macos",target_os="linux"))]
    pub(crate) use acquire::{DownloadJob,Verified};

    fn listing_path(path: &str) -> bool {
        path == ROOT_PATH || matches!(path,
            "/repos/JediRhymeTrix/PresSense/releases?per_page=20&page=1" |
            "/repos/JediRhymeTrix/PresSense/releases?per_page=20&page=2" |
            "/repos/JediRhymeTrix/PresSense/releases?per_page=20&page=3")
    }

    fn singleton(headers: &header::HeaderMap, name: header::HeaderName) -> Result<Option<&str>, Error> {
        let mut values = headers.get_all(name).iter();
        let first = values.next().map(|value| value.to_str().map_err(|_| Error::BadResponse)).transpose()?;
        if values.next().is_some() { return Err(Error::BadResponse); }
        Ok(first)
    }

    fn read_error(error: reqwest::Error) -> Error {
        if error.is_timeout() { Error::TimedOut } else { Error::Transfer }
    }

    async fn read_http(client: &Client, url: String, cap: usize) -> Result<Response, Error> {
        let mut reply = client.get(&url)
            .header(header::ACCEPT, "application/vnd.github+json")
            .header(header::ACCEPT_ENCODING, "identity")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send().await.map_err(read_error)?;
        if reply.status() != reqwest::StatusCode::OK || reply.url().as_str() != url {
            return Err(Error::BadResponse);
        }
        let encoding = singleton(reply.headers(), header::CONTENT_ENCODING)?;
        let media = singleton(reply.headers(), header::CONTENT_TYPE)?
            .and_then(|value| value.split(';').next()).map(str::trim);
        if encoding.is_some_and(|value| !value.eq_ignore_ascii_case("identity"))
            || !media.is_some_and(|value| value.eq_ignore_ascii_case("application/json")
                || value.eq_ignore_ascii_case("application/vnd.github+json"))
        { return Err(Error::BadResponse); }
        let measured = reply.content_length().map(|size| usize::try_from(size).unwrap_or(usize::MAX));
        let allowed = measured.unwrap_or(cap);
        if allowed > cap { return Err(Error::TooLarge); }
        // Fixed capacity before any network-derived bytes are copied. An
        // oversized body cannot trigger a Vec growth or a successful result.
        let mut body = Vec::with_capacity(allowed);
        while let Some(bytes) = reply.chunk().await.map_err(read_error)? {
            if bytes.len() > allowed - body.len() { return Err(Error::TooLarge); }
            body.extend_from_slice(&bytes);
        }
        if body.is_empty() || measured.is_some_and(|size| size != body.len()) {
            return Err(Error::BadResponse);
        }
        Ok(Response { status: 200, final_url: url, body })
    }

    async fn outward<T>(allowed: &(dyn Fn() -> bool + Send + Sync), scope: &Scope<'_>,
        request: impl std::future::Future<Output = Result<T, Error>>) -> Result<T, Error> {
        scope.check()?;
        if !allowed() { return Err(Error::Cancelled); }
        scope.check()?;
        request.await
    }

    fn discover(installed: &Version, channel: Channel, cancel: &Cancel,
        scope: &Scope<'_>, allowed: &Authority) -> Result<Option<Candidate>, Error>
    {
        scope.check()?;
        if !allowed() { return Err(Error::Cancelled); }
        // A sole, short-lived current-thread runtime on the existing owner
        // worker. Hickory does cancellable I/O instead of blocking system DNS.
        let runtime = runtime::Builder::new_current_thread().enable_all()
            .build().map_err(|_| Error::Transfer)?;
        let client = runtime.block_on(async { client(true) })?;
        let result = update_discovery::discover(&mut |request: &Request, scope| {
            if request.host() != "api.github.com" || !listing_path(request.path()) {
                return Err(Error::WrongIdentity);
            }
            if !allowed() { return Err(Error::Cancelled); }
            let url = request.url();
            runtime.block_on(guarded(cancel, scope,
                outward(allowed.as_ref(), scope, read_http(&client, url, request.limit()))))
        }, scope, installed, channel);
        drop(client);
        drop(runtime); // sockets/runtime are retired before publishing a result.
        if !allowed() { return Err(Error::Cancelled); }
        scope.check().and(result).map(|rows| rows.into_iter().next())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{future::pending, io::{Read, Write}, net::TcpListener};

        fn runtime() -> runtime::Runtime {
            runtime::Builder::new_current_thread().enable_all().build().unwrap()
        }

        fn loopback(make_response: impl FnOnce(&str) -> &'static str + Send + 'static, cap: usize)
            -> Result<Response, Error>
        {
            let tcp = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let url = format!("http://{}/fixture", tcp.local_addr().unwrap());
            let address = url.clone();
            let server = std::thread::spawn(move || {
                let (mut conn, _) = tcp.accept().unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut prefix = Vec::new();
                while !prefix.ends_with(b"\r\n\r\n") {
                    let mut byte = [0; 1];
                    conn.read_exact(&mut byte).unwrap();
                    prefix.push(byte[0]);
                    assert!(prefix.len() < 8192);
                }
                let prefix = String::from_utf8(prefix).unwrap().to_ascii_lowercase();
                assert!(prefix.starts_with("get /fixture http/1.1\r\n"));
                assert!(prefix.contains("accept-encoding: identity\r\n"));
                for blocked in ["authorization:", "proxy-authorization:", "cookie:", "referer:"] {
                    assert!(!prefix.contains(blocked));
                }
                conn.write_all(make_response(&address).as_bytes()).unwrap();
            });
            let runtime = runtime();
            let cancel = Cancel::default();
            let scope = Scope { stop: &cancel.stop, deadline: Instant::now() + Duration::from_secs(3) };
            let result = runtime.block_on(async {
                let client = client(false).unwrap(); // plain HTTP loopback only, never production.
                guarded(&cancel, &scope, read_http(&client, url, cap)).await
            });
            server.join().unwrap();
            result
        }

        #[test]
        fn revoked_owner_authority_prevents_first_or_next_outward_request() {
            let cancel = Cancel::default();
            let scope = Scope { stop: &cancel.stop, deadline: Instant::now() + Duration::from_secs(1) };
            let current = AtomicBool::new(false);
            let calls = std::sync::atomic::AtomicUsize::new(0);
            let request = || async { calls.fetch_add(1, Ordering::AcqRel); Ok(()) };
            let allowed = || current.load(Ordering::Acquire);
            runtime().block_on(async {
                assert_eq!(outward(&allowed, &scope, request()).await, Err(Error::Cancelled));
                assert_eq!(calls.load(Ordering::Acquire), 0);
                current.store(true, Ordering::Release);
                assert_eq!(outward(&allowed, &scope, request()).await, Ok(()));
                current.store(false, Ordering::Release);
                assert_eq!(outward(&allowed, &scope, request()).await, Err(Error::Cancelled));
                assert_eq!(calls.load(Ordering::Acquire), 1);
            });
        }

        #[test]
        fn informational_loopback_accepts_one_bounded_json_body() {
            let result = loopback(|_| "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}", 2);
            assert_eq!(result.unwrap().body, b"{}");
        }

        #[test]
        fn informational_loopback_refuses_redirects_encodings_and_oversize() {
            let redirect = loopback(|_| "HTTP/1.1 302 Found\r\nLocation: /do-not-follow\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}", 2);
            assert!(matches!(redirect, Err(Error::BadResponse)));
            let encoding = loopback(|_| "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}", 2);
            assert!(matches!(encoding, Err(Error::BadResponse)));
            let duplicate = loopback(|_| "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}", 2);
            assert!(matches!(duplicate, Err(Error::BadResponse)));
            let declared = loopback(|_| "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 9\r\nConnection: close\r\n\r\n123456789", 2);
            assert!(matches!(declared, Err(Error::TooLarge)));
            let streamed = loopback(|_| "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\n[  ]\r\n0\r\n\r\n", 2);
            assert!(matches!(streamed, Err(Error::TooLarge)));
        }

        #[test]
        fn informational_cancel_drops_in_flight_future_and_fences_late_success() {
            let canceler = Cancel::default();
            let reached = Notify::new();
            let retired = AtomicBool::new(false);
            struct Retirement<'a>(&'a AtomicBool);
            impl Drop for Retirement<'_> {
                fn drop(&mut self) { self.0.store(true, Ordering::Release); }
            }
            let scope = Scope { stop: &canceler.stop, deadline: Instant::now() + Duration::from_secs(3) };
            runtime().block_on(async {
                let action = guarded(&canceler, &scope, async {
                    let _retirement = Retirement(&retired);
                    reached.notify_one();
                    pending::<Result<(), Error>>().await
                });
                let stop = async {
                    reached.notified().await;
                    canceler.request();
                };
                let (result, ()) = tokio::join!(action, stop);
                assert_eq!(result, Err(Error::Cancelled));
                assert!(retired.load(Ordering::Acquire));
                assert_eq!(guarded(&canceler, &scope, async { Ok(()) }).await, Err(Error::Cancelled));
            });
            let late = Cancel::default();
            let scope = Scope { stop: &late.stop, deadline: Instant::now() + Duration::from_secs(3) };
            let result = runtime().block_on(guarded(&late, &scope, async { late.request(); Ok(1) }));
            assert_eq!(result, Err(Error::Cancelled));
        }

        #[test]
        fn informational_only_one_job_until_native_retirement() {
            let first = Admission::take().unwrap();
            assert!(Admission::take().is_none());
            drop(first);
            assert!(Admission::take().is_some());
        }

        #[test]
        fn informational_cancel_closes_a_real_stalled_loopback_response() {
            let tcp = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let url = format!("http://{}/fixture", tcp.local_addr().unwrap());
            let (opened, accepted) = tokio::sync::oneshot::channel();
            let server = std::thread::spawn(move || {
                let (mut conn, _) = tcp.accept().unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut prefix = Vec::new();
                while !prefix.ends_with(b"\r\n\r\n") {
                    let mut byte = [0; 1];
                    conn.read_exact(&mut byte).unwrap();
                    prefix.push(byte[0]);
                    assert!(prefix.len() < 8192);
                }
                conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 8\r\n\r\n{").unwrap();
                opened.send(()).unwrap();
                let mut byte = [0; 1];
                match conn.read(&mut byte) {
                    Ok(0) => true,
                    Err(error) => matches!(error.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted),
                    _ => false,
                }
            });
            let cancel = Cancel::default();
            let scope = Scope { stop: &cancel.stop, deadline: Instant::now() + Duration::from_secs(3) };
            let runtime = runtime();
            let result = runtime.block_on(async {
                let client = client(false).unwrap();
                let control = async {
                    accepted.await.unwrap();
                    cancel.request();
                };
                let (result, ()) = tokio::join!(guarded(&cancel, &scope, read_http(&client, url, 8)), control);
                result
            });
            drop(runtime);
            assert!(matches!(result, Err(Error::Cancelled)));
            assert!(server.join().unwrap());
        }

        #[test]
        fn informational_shares_original_deadline_and_rejects_non_check_routes() {
            let cancel = Cancel::default();
            let scope = Scope { stop: &cancel.stop, deadline: Instant::now() + Duration::from_millis(20) };
            let result = runtime().block_on(guarded(&cancel, &scope, pending::<Result<(), Error>>()));
            assert_eq!(result, Err(Error::TimedOut));
            assert!(listing_path(ROOT_PATH));
            assert!(listing_path("/repos/JediRhymeTrix/PresSense/releases?per_page=20&page=3"));
            for rejected in [
                "/repos/JediRhymeTrix/PresSense/releases?per_page=20&page=4",
                "/repos/JediRhymeTrix/PresSense/releases/assets/1",
                "/repos/JediRhymeTrix/PresSense/attestations/sha256:test",
                "/repos/JediRhymeTrix/PresSense/git/ref/tags/v0.2.0",
                "/repos/JediRhymeTrix/Other",
            ] { assert!(!listing_path(rejected)); }
        }
    }

    pub(crate) struct InfoJob {
        cancel: Arc<Cancel>,
        result: mpsc::Receiver<Result<Option<Candidate>, Error>>,
        done: Option<std::thread::JoinHandle<()>>,
        deadline: Instant,
    }
    impl InfoJob {
        pub(crate) fn start(installed: Version, channel: Channel,
            wake: impl FnOnce() + Send + 'static) -> Option<Self>
        {
            Self::start_guarded(installed, channel, Arc::new(|| true), wake)
        }

        pub(crate) fn start_guarded(installed: Version, channel: Channel, allowed: Authority,
            wake: impl FnOnce() + Send + 'static) -> Option<Self>
        {
            if !allowed() { return None; }
            let permit = Admission::take()?;
            let cancel = Arc::new(Cancel::default());
            let local = Arc::clone(&cancel);
            let (send, result) = mpsc::sync_channel(1);
            let deadline = Instant::now() + BUDGET;
            let done = std::thread::Builder::new().name("PresSense update information".into())
                .spawn(move || {
                    let scope = Scope { stop: &local.stop, deadline };
                    let value = discover(&installed, channel, &local, &scope, &allowed);
                    drop(permit);
                    if send.send(scope.check().and(value)).is_ok() { wake(); }
                }).ok()?;
            Some(Self { cancel, result, done: Some(done), deadline })
        }
        pub(crate) fn cancel(&self) { self.cancel.request(); }
        pub(crate) fn poll(&self) -> Option<Result<Option<Candidate>, Error>> {
            let read = match self.result.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Disconnected) => Err(Error::Transfer),
                Err(mpsc::TryRecvError::Empty) => return None,
            };
            let scope = Scope { stop: &self.cancel.stop, deadline: self.deadline };
            Some(scope.check().and(read))
        }
    }
    impl Drop for InfoJob {
        fn drop(&mut self) {
            self.cancel();
            if self.done.as_ref().is_some_and(|worker| worker.is_finished()) {
                let _ = self.done.take().unwrap().join();
            }
            // An in-flight worker is never joined on the GUI; cancellation
            // closes its runtime or the one absolute deadline does.
        }
    }
}

#[cfg(all(feature = "informational-update-check", any(windows, target_os = "linux", target_os = "macos")))]
pub(crate) use transport::InfoJob;
#[cfg(all(feature="informational-update-check",any(target_os="macos",target_os="linux")))]
pub(crate) use transport::DownloadJob;

#[cfg(not(all(feature = "informational-update-check", any(windows, target_os = "linux", target_os = "macos"))))]
pub(crate) struct InfoJob;
#[cfg(not(all(feature = "informational-update-check", any(windows, target_os = "linux", target_os = "macos"))))]
impl InfoJob {
    pub(crate) fn start(_: Version, _: Channel, _: impl FnOnce() + Send + 'static) -> Option<Self> { None }
    pub(crate) fn start_guarded(_: Version, _: Channel, _: Authority, _: impl FnOnce() + Send + 'static) -> Option<Self> { None }
    pub(crate) fn cancel(&self) {}
    pub(crate) fn poll(&self) -> Option<Result<Option<Candidate>, Error>> { None }
}
