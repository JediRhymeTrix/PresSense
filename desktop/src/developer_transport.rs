//! Policy-bound webhook POST via reqwest + standard Rustls verification.
//! Never use the HTTP client's default DNS, proxy, redirect, retry or cookies.
//! This adapter is not linked to active settings until exact integration review.
use crate::{
    developer_endpoint::{Endpoint, MAX_RESOLVED_ADDRESSES},
    developer_webhooks::{Cancellation, Failure, Transport},
};
use hickory_resolver::proto::rr::RData;
use reqwest::{dns::{Name, Resolve, Resolving}, header, redirect::Policy};
use std::{future::Future, io, net::SocketAddr, sync::Arc, time::Instant};
use url::Host;

const MAX_JSON_BYTES: usize = 1024;

fn lease_status(deadline: Instant, cancel: &Cancellation) -> Result<(), Failure> {
    if cancel.is_cancelled() { return Err(Failure::Cancelled); }
    if Instant::now() >= deadline { return Err(Failure::Timeout); }
    Ok(())
}

fn initialize_checked<'a, T>(
    slot: &'a mut Option<T>,
    initialize: impl FnOnce() -> Result<T, Failure>,
    deadline: Instant,
    cancel: &Cancellation,
) -> Result<&'a T, Failure> {
    lease_status(deadline, cancel)?;
    if slot.is_none() { *slot = Some(initialize()?); }
    // The OS's synchronous resolver setup can outlive a revoked lease.
    // Do not expose the configured hostname after control returns.
    lease_status(deadline, cancel)?;
    slot.as_ref().ok_or(Failure::Unsupported)
}

async fn dns_dispatch<R, F: Future<Output = R>>(
    deadline: Instant,
    cancel: &Cancellation,
    lookup: impl FnOnce() -> F,
) -> Result<R, Failure> {
    // Polled separately for A and AAAA: construction and the first poll stay
    // immediately behind their own fence, including after synchronous setup.
    lease_status(deadline, cancel)?;
    Ok(lookup().await)
}

trait Addresses: Send + 'static {
    fn resolve(&mut self, host: &str, port: u16, deadline: Instant, cancel: &Cancellation)
        -> impl Future<Output = Result<Vec<SocketAddr>, Failure>>;
}

#[derive(Default)]
pub struct SystemDns(Option<hickory_resolver::TokioResolver>);

impl Addresses for SystemDns {
    async fn resolve(&mut self, host: &str, port: u16, deadline: Instant, cancel: &Cancellation) -> Result<Vec<SocketAddr>, Failure> {
        let resolver = initialize_checked(&mut self.0, || {
            // A one-time synchronous OS configuration read runs only on the
            // delivery worker; cutoff and revocation are rechecked on return.
            hickory_resolver::TokioResolver::builder_tokio()
                .map_err(|_| Failure::Unsupported)?.build().map_err(|_| Failure::Unsupported)
        }, deadline, cancel)?;
        // Absolute name: do not try system search suffixes or the OS thread
        // pool. Resolve both families; a private address among public answers
        // fails closed and no second/default resolution occurs in the client.
        let fqdn = format!("{host}.");
        let (v4, v6) = tokio::join!(
            dns_dispatch(deadline, cancel, || resolver.ipv4_lookup(fqdn.clone())),
            dns_dispatch(deadline, cancel, || resolver.ipv6_lookup(fqdn.clone())),
        );

        let mut result = Vec::new();
        match v4? {
            Ok(answers) => {
                for answer in answers.answers() {
                    let ip = match &answer.data {
                        RData::A(ip) => std::net::IpAddr::V4(ip.0),
                        RData::AAAA(ip) => std::net::IpAddr::V6(ip.0),
                        _ => continue,
                    };
                    if result.len() == MAX_RESOLVED_ADDRESSES { return Err(Failure::Rejected); }
                    result.push(SocketAddr::new(ip, port));
                }
            }
            Err(e) if e.is_no_records_found() => {}
            Err(_) => return Err(Failure::Io),
        }
        match v6? {
            Ok(answers) => {
                for answer in answers.answers() {
                    let ip = match &answer.data {
                        RData::A(ip) => std::net::IpAddr::V4(ip.0),
                        RData::AAAA(ip) => std::net::IpAddr::V6(ip.0),
                        _ => continue,
                    };
                    if result.len() == MAX_RESOLVED_ADDRESSES { return Err(Failure::Rejected); }
                    result.push(SocketAddr::new(ip, port));
                }
            }
            Err(e) if e.is_no_records_found() => {}
            Err(_) => return Err(Failure::Io),
        }
        Ok(result)
    }
}

struct NoFallback;
impl Resolve for NoFallback {
    fn resolve(&self, _: Name) -> Resolving {
        Box::pin(async { Err(io::Error::new(io::ErrorKind::PermissionDenied, "unapproved DNS lookup").into()) })
    }
}

pub struct Sender<R = SystemDns> {
    runtime: Option<tokio::runtime::Runtime>,
    resolver: R,
}

impl Default for Sender<SystemDns> {
    fn default() -> Self { Self { runtime: None, resolver: SystemDns::default() } }
}

impl<R: Addresses> Transport for Sender<R> {
    fn post(&mut self, endpoint: &Endpoint, body: &[u8], deadline: Instant, cancel: &Cancellation) -> Result<(), Failure> {
        if cancel.is_cancelled() { return Err(Failure::Cancelled); }
        if Instant::now() >= deadline { return Err(Failure::Timeout); }
        if body.is_empty() || body.len() > MAX_JSON_BYTES { return Err(Failure::Rejected); }
        if self.runtime.is_none() {
            self.runtime = Some(tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|_| Failure::Unsupported)?);
        }
        let runtime = self.runtime.as_mut().ok_or(Failure::Unsupported)?;
        let resolver = &mut self.resolver;
        let outcome = runtime.block_on(async {
            tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(Failure::Cancelled),
                done = tokio::time::timeout_at(deadline.into(), send(resolver, endpoint, body, deadline, cancel)) =>
                    done.unwrap_or(Err(Failure::Timeout)),
            }
        });
        cancel.forget_waiter();
        outcome
    }
}

async fn send(
    resolver: &mut impl Addresses,
    endpoint: &Endpoint,
    body: &[u8],
    deadline: Instant,
    cancel: &Cancellation,
) -> Result<(), Failure> {
    let url = endpoint.request_url();
    let port = url.port_or_known_default().ok_or(Failure::Rejected)?;
    let host = url.host().ok_or(Failure::Rejected)?;
    let addresses = match host {
        Host::Ipv4(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Ipv6(ip) => vec![SocketAddr::new(ip.into(), port)],
        Host::Domain(host) => resolver.resolve(host, port, deadline, cancel).await?,
    };
    endpoint.validate_resolution(&addresses).map_err(|_| Failure::Rejected)?;
    if cancel.is_cancelled() { return Err(Failure::Cancelled); }
    if Instant::now() >= deadline { return Err(Failure::Timeout); }

    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let client = pinned_client(url.host(), &addresses, roots)?;
    if cancel.is_cancelled() { return Err(Failure::Cancelled); }
    let remaining = deadline.checked_duration_since(Instant::now()).ok_or(Failure::Timeout)?;
    let response = client.post(url.clone()).timeout(remaining)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::USER_AGENT, "PresSense-Webhook/1")
        .header(header::CONNECTION, "close")
        .body(body.to_vec()).send().await
        .map_err(|e| if e.is_timeout() { Failure::Timeout } else { Failure::Io })?;
    // No response body, URL, redirect Location or HTTP-library error is ever
    // projected or logged. The connection closes rather than draining body.
    if response.status().is_success() { Ok(()) } else { Err(Failure::Rejected) }
}

fn pinned_client(
    host: Option<Host<&str>>,
    addresses: &[SocketAddr],
    roots: rustls::RootCertStore,
) -> Result<reqwest::Client, Failure> {
    // Use standard public roots and normal hostname/SNI, not a replaced URI
    // host, a homegrown TLS path, ambient client certs or platform-chain AIA.
    // All connection addresses came from the exact validation above.
    #[allow(deprecated)]
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions().map_err(|_| Failure::Unsupported)?
        .with_root_certificates(roots).with_no_client_auth();
    let mut builder = reqwest::Client::builder().tls_backend_preconfigured(tls)
        .dns_resolver(Arc::new(NoFallback))
        .redirect(Policy::none()).retry(reqwest::retry::never())
        .referer(false).no_proxy().connection_verbose(false)
        .http1_only().pool_max_idle_per_host(0);
    if let Some(Host::Domain(host)) = host { builder = builder.resolve_to_addrs(host, addresses); }
    builder.build().map_err(|_| Failure::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, net::TcpListener, sync::mpsc, thread, time::Duration};

    struct Never;
    impl Addresses for Never {
        async fn resolve(&mut self, _: &str, _: u16, _: Instant, _: &Cancellation) -> Result<Vec<SocketAddr>, Failure> {
            panic!("literal only: DNS must not run")
        }
    }

    fn loopback(port: u16, secret_path: &str) -> Endpoint {
        Endpoint::parse(&format!("http://127.0.0.1:{port}/{secret_path}"), true).unwrap()
    }

    fn accept_before(listener: &TcpListener, limit: Duration) -> Option<std::net::TcpStream> {
        listener.set_nonblocking(true).unwrap();
        let cutoff = Instant::now() + limit;
        loop {
            match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(false).unwrap();
                    socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                    return Some(socket);
                }
                Err(ref e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < cutoff =>
                    thread::sleep(Duration::from_millis(5)),
                Err(_) => return None,
            }
        }
    }

    fn read_fixture_call(mut socket: &std::net::TcpStream) -> String {
        let mut result = Vec::new();
        while result.len() < 1024 {
            let mut byte = [0u8];
            socket.read_exact(&mut byte).unwrap();
            result.push(byte[0]);
            if result.ends_with(b"\r\n\r\n{}") { break; }
        }
        String::from_utf8(result).unwrap()
    }

    #[test]
    fn exact_one_loopback_post_redirect_not_followed() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let mut stream = accept_before(&listener, Duration::from_secs(2)).unwrap();
            let request = read_fixture_call(&stream);
            assert!(request.starts_with("POST /exact-fixture-path HTTP/1.1\r\n"));
            assert!(!request.contains("authorization:") && !request.contains("cookie:"));
            write!(stream, "HTTP/1.1 302 Found\r\nContent-Length: 0\r\nLocation: http://127.0.0.1:{port}/should-not-run\r\n\r\n").unwrap();
            drop(stream);
            assert!(accept_before(&listener, Duration::from_millis(200)).is_none());
        });
        let mut sender = Sender { runtime: None, resolver: Never };
        let cancel = Cancellation::default();
        let got = sender.post(&loopback(port,"exact-fixture-path"), b"{}", Instant::now() + Duration::from_secs(2), &cancel);
        assert_eq!(got, Err(Failure::Rejected));
        server.join().unwrap();
    }

    #[test]
    fn timely_success_only_for_http_2xx() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let mut stream = accept_before(&listener, Duration::from_secs(2)).unwrap();
            assert!(read_fixture_call(&stream).starts_with("POST /valid-fixture HTTP/1.1\r\n"));
            stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        let mut sender = Sender { runtime: None, resolver: Never };
        assert_eq!(sender.post(&loopback(port,"valid-fixture"), b"{}", Instant::now() + Duration::from_secs(2), &Default::default()), Ok(()));
        server.join().unwrap();
    }

    #[test]
    fn returned_private_or_mixed_answers_refuse_before_any_connect() {
        struct Mock(Vec<SocketAddr>);
        impl Addresses for Mock {
            async fn resolve(&mut self, host: &str, port: u16, _: Instant, _: &Cancellation) -> Result<Vec<SocketAddr>, Failure> {
                assert_eq!((host,port), ("example.net",443));
                Ok(std::mem::take(&mut self.0))
            }
        }
        for result in [vec!["127.0.0.1:443"], vec!["8.8.8.8:443", "127.0.0.1:443"]] {
            let mut sender = Sender { runtime: None, resolver: Mock(result.into_iter().map(|s| s.parse().unwrap()).collect()) };
            let target=Endpoint::parse("https://example.net/hook", false).unwrap();
            assert_eq!(sender.post(&target,b"{}",Instant::now()+Duration::from_secs(1), &Default::default()), Err(Failure::Rejected));
        }
    }

    #[test]
    #[ignore = "run with tools/test_developer_tls.py for private ephemeral certificates"]
    fn pinned_local_tls_preserves_sni_fails_closed_and_never_posts_untrusted() {
        use rustls::{pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer}, ServerConfig, ServerConnection, StreamOwned};
        use std::path::PathBuf;

        fn provider() -> Arc<rustls::crypto::CryptoProvider> {
            #[allow(deprecated)] // Established classical TLS; no test bypass.
            Arc::new(rustls::crypto::ring::default_provider())
        }
        let fixture=PathBuf::from(std::env::var_os("PRESSENSE_LOCAL_TLS_FIXTURE").expect("use the test runner"));
        let root=CertificateDer::from(std::fs::read(fixture.join("root.der")).unwrap());
        let leaf=CertificateDer::from(std::fs::read(fixture.join("leaf.der")).unwrap());
        let key=PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(std::fs::read(fixture.join("leaf-key.der")).unwrap()));
        let server_config=Arc::new(ServerConfig::builder_with_provider(provider()).with_safe_default_protocol_versions().unwrap()
            .with_no_client_auth().with_single_cert(vec![leaf],key).unwrap());
        let mut fixture_roots=rustls::RootCertStore::empty();
        fixture_roots.add(root).unwrap();

        // All sockets are hardwired loopback. Injected trust/addresses exist
        // only in this fixture; production send() always validates before this
        // client builder and uses bundled public anchors.
        for (host, trust, should_deliver) in [
            ("hook.example.net", true, true),
            ("another.example.net", true, false),
            ("hook.example.net", false, false),
        ] {
            let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
            let addr=listener.local_addr().unwrap();
            let config=Arc::clone(&server_config);
            let server=thread::spawn(move || {
                let socket=accept_before(&listener, Duration::from_secs(2)).unwrap();
                socket.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut stream=StreamOwned::new(ServerConnection::new(config).unwrap(),socket);
                let mut observed=Vec::new();
                while observed.len() < 1024 {
                    let mut byte=[0];
                    match stream.read(&mut byte) {
                        Ok(1) => observed.push(byte[0]),
                        _ => break,
                    }
                    if observed.ends_with(b"\r\n\r\n{}") { break; }
                }
                assert_eq!(stream.conn.server_name(),Some(host),"original URI name is the TLS SNI");
                if should_deliver {
                    assert!(observed.starts_with(b"POST /loopback-probe HTTP/1.1\r\n"));
                    stream.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n").unwrap();
                    stream.flush().unwrap();
                } else {
                    assert!(observed.is_empty(),"certificate failure must precede any application bytes");
                }
            });
            let url=url::Url::parse(&format!("https://{host}:{}/loopback-probe",addr.port())).unwrap();
            let roots=if trust { fixture_roots.clone() } else {
                rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
            };
            let runtime=tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let outcome=runtime.block_on(async {
                pinned_client(url.host(), &[addr], roots).unwrap().post(url)
                    .timeout(Duration::from_secs(2)).body("{}").send().await
            });
            if should_deliver { assert_eq!(outcome.unwrap().status(), reqwest::StatusCode::NO_CONTENT); }
            else { assert!(outcome.is_err()); }
            server.join().unwrap();
        }
    }

    #[test]
    fn revoke_during_resolver_setup_never_dispatches_configured_hostname() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct BlockingSetup {
            ready: Option<()>,
            entered: mpsc::Sender<()>,
            release: mpsc::Receiver<()>,
            polls: Arc<AtomicUsize>,
        }
        impl Addresses for BlockingSetup {
            async fn resolve(&mut self, _: &str, _: u16, deadline: Instant, cancel: &Cancellation) -> Result<Vec<SocketAddr>, Failure> {
                initialize_checked(&mut self.ready, || {
                    self.entered.send(()).unwrap();
                    self.release.recv_timeout(Duration::from_secs(1)).unwrap();
                    Ok(())
                },deadline,cancel)?;
                dns_dispatch(deadline,cancel, || {
                    self.polls.fetch_add(1,Ordering::Relaxed);
                    async { Vec::new() }
                }).await
            }
        }
        let (entered,admitted)=mpsc::channel();
        let (release,blocked)=mpsc::channel();
        let cancel=Arc::new(Cancellation::default());
        let child_cancel=cancel.clone();
        let polls=Arc::new(AtomicUsize::new(0));
        let child_polls=polls.clone();
        let child=thread::spawn(move || {
            let mut sender=Sender {runtime:None,resolver:BlockingSetup {ready:None,entered,release:blocked,polls:child_polls}};
            let endpoint=Endpoint::parse("https://example.net/one-shot", false).unwrap();
            sender.post(&endpoint,b"{}",Instant::now()+Duration::from_secs(2),&child_cancel)
        });
        admitted.recv_timeout(Duration::from_secs(1)).unwrap();
        cancel.cancel();
        release.send(()).unwrap();
        assert_eq!(child.join().unwrap(),Err(Failure::Cancelled));
        assert_eq!(polls.load(Ordering::Relaxed),0,"revoked hostname never reached the resolver");
    }

    #[test]
    fn deadline_and_explicit_cancel_interrupt_pending_dns_without_socket_or_poll_loop() {
        struct Stall(Option<mpsc::Sender<()>>);
        impl Addresses for Stall {
            async fn resolve(&mut self, _: &str, _: u16, _: Instant, _: &Cancellation) -> Result<Vec<SocketAddr>, Failure> {
                if let Some(started) = self.0.take() { started.send(()).unwrap(); }
                std::future::pending().await
            }
        }
        let target=Endpoint::parse("https://example.net/hook", false).unwrap();
        let mut sender=Sender {runtime:None,resolver:Stall(None)};
        assert_eq!(sender.post(&target,b"{}",Instant::now()+Duration::from_millis(30), &Default::default()), Err(Failure::Timeout));
        let (a,b)=mpsc::channel();
        let cancel=Arc::new(Cancellation::default());
        let signal=Arc::clone(&cancel);
        let job=thread::spawn(move || {
            let mut sender=Sender {runtime:None,resolver:Stall(Some(a))};
            sender.post(&target,b"{}",Instant::now()+Duration::from_secs(2), &signal)
        });
        b.recv_timeout(Duration::from_secs(1)).unwrap();
        cancel.cancel();
        assert_eq!(job.join().unwrap(), Err(Failure::Cancelled));
    }
}
