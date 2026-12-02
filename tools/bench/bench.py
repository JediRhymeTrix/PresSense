"""Local-only Windows PresSense bench runner. Python 3.11+, standard library."""
import argparse, csv, ctypes as C, hashlib, json, math, os, platform, re, statistics, subprocess as S, sys, threading, time
from datetime import datetime, timezone
from pathlib import Path

SCHEMA = 1
CLOCK = time.perf_counter_ns
ROOT = Path.cwd()

def utc(): return datetime.now(timezone.utc).isoformat()
def save(path, obj): Path(path).write_text(json.dumps(obj, indent=2, allow_nan=False)+'\n', encoding='utf-8')
def sha(p): return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def stats(values):
    v = sorted(values)
    if not v: return {'n': 0, 'mean': None, 'median': None, 'p95': None, 'max': None}
    return dict(n=len(v), mean=statistics.fmean(v), median=statistics.median(v), p95=v[math.ceil(.95*len(v))-1], max=v[-1])
def win():
    if os.name != 'nt': raise SystemExit('Windows is required for live capture.')
def newdir(p):
    p=Path(p).resolve(); p.mkdir(parents=True, exist_ok=False); return p

def command(out, name, args, timeout=90, cwd=None):
    start=CLOCK(); data={'argv':list(map(str,args)), 'start_utc':utc(), 'start_qpc_ns':start}
    try:
        p=S.run(list(map(str,args)), capture_output=True, timeout=timeout, cwd=cwd)
        data['exit_code']=p.returncode
        (out/(name+'.stdout.txt')).write_bytes(p.stdout); (out/(name+'.stderr.txt')).write_bytes(p.stderr)
    except (OSError,S.TimeoutExpired) as e:
        data['error']=str(e); data['exit_code']=None
        if isinstance(e,S.TimeoutExpired):
            (out/(name+'.stdout.txt')).write_bytes(e.stdout or b''); (out/(name+'.stderr.txt')).write_bytes(e.stderr or b'')
    data['end_qpc_ns']=CLOCK(); save(out/(name+'.json'),data); return data['exit_code']

def profile(src, dst, updates):
    lines=Path(src).read_text(encoding='ascii').splitlines(); seen=set(); result=[]
    for line in lines:
        key=line.split('=',1)[0].strip() if '=' in line and not line.lstrip().startswith('#') else None
        if key in updates:
            if key in seen: raise ValueError('duplicate profile key: '+key)
            seen.add(key); result.append(f'{key}={updates[key]}')
        else: result.append(line)
    result.extend(f'{k}={v}' for k,v in updates.items() if k not in seen)
    dst.write_text('\n'.join(result)+'\n',encoding='ascii')

def changes(a):
    active=a.mode in ('sleep','animation','lock','partial')
    return dict(away_action='sleep' if active else 'os_idle', wake_route_port=a.port if active else '',
                animation=a.animation if a.mode=='animation' else 'instant',
                keep_awake_display='true' if a.mode=='requests' and a.request in ('display','both') else 'false',
                keep_awake_system='true' if a.mode=='requests' and a.request in ('system','both') else 'false',
                auto_lock_ms=str(a.lock_ms if a.mode=='lock' else 0),
                **({'absence_ms':str(a.absence_ms)} if a.absence_ms is not None else {}))

class Sampler:
    def __init__(self,pid):
        win(); from ctypes import wintypes as W
        self.k=C.WinDLL('kernel32',use_last_error=True); self.ps=C.WinDLL('psapi',use_last_error=True)
        class IO(C.Structure): _fields_=[(x,C.c_ulonglong) for x in ('read_ops','write_ops','other_ops','read_bytes','write_bytes','other_bytes')]
        class MEM(C.Structure): _fields_=[('cb',W.DWORD),('faults',W.DWORD)]+[(x,C.c_size_t) for x in ('peak_ws','ws','peak_paged','paged','peak_nonpaged','nonpaged','pagefile','peak_pagefile','private')]
        class MEM2(C.Structure): _fields_=MEM._fields_+[("private_ws",C.c_size_t),("shared_commit",C.c_ulonglong)]
        self.IO,self.MEM,self.MEM2,self.FT=IO,MEM,MEM2,W.FILETIME
        self.k.OpenProcess.argtypes=[W.DWORD,W.BOOL,W.DWORD]; self.k.OpenProcess.restype=W.HANDLE
        self.k.CloseHandle.argtypes=[W.HANDLE]; self.k.CloseHandle.restype=W.BOOL
        self.k.GetProcessTimes.argtypes=[W.HANDLE]+[C.POINTER(W.FILETIME)]*4; self.k.GetProcessTimes.restype=W.BOOL
        self.k.GetProcessIoCounters.argtypes=[W.HANDLE,C.POINTER(IO)]; self.k.GetProcessIoCounters.restype=W.BOOL
        self.ps.GetProcessMemoryInfo.argtypes=[W.HANDLE,C.POINTER(MEM),W.DWORD]; self.ps.GetProcessMemoryInfo.restype=W.BOOL
        self.h=self.k.OpenProcess(0x0400|0x0010,False,pid)
        if not self.h: raise C.WinError(C.get_last_error())
        self.pid=pid; self.ex2=None
    def read(self):
        ft=[self.FT() for _ in range(4)]; io=self.IO()
        if not self.k.GetProcessTimes(self.h,*map(C.byref,ft)):raise C.WinError(C.get_last_error())
        if not self.k.GetProcessIoCounters(self.h,C.byref(io)):raise C.WinError(C.get_last_error())
        private_ws=None
        if self.ex2 is not False:
            m2=self.MEM2();m2.cb=C.sizeof(m2)
            if self.ps.GetProcessMemoryInfo(self.h,C.cast(C.byref(m2),C.POINTER(self.MEM)),m2.cb):
                self.ex2=True;m=m2;private_ws=m2.private_ws
            elif self.ex2 is True:raise C.WinError(C.get_last_error())
            else:self.ex2=False
        if self.ex2 is False:
            m=self.MEM();m.cb=C.sizeof(m)
            if not self.ps.GetProcessMemoryInfo(self.h,C.byref(m),m.cb):raise C.WinError(C.get_last_error())
        ticks=lambda f:(f.dwHighDateTime<<32)|f.dwLowDateTime
        return dict(qpc_ns=CLOCK(), pid=self.pid, creation_filetime=ticks(ft[0]),cpu_100ns=ticks(ft[2])+ticks(ft[3]),working_set_bytes=m.ws,peak_working_set_bytes=m.peak_ws,private_bytes=m.private,private_working_set_bytes=private_ws,peak_private_bytes=m.peak_pagefile,page_faults=m.faults,**{k:getattr(io,k) for k,_ in io._fields_})
    def close(self): self.k.CloseHandle(self.h)

def delta(a,b,cores):
    dt=(b['qpc_ns']-a['qpc_ns'])/1e9
    if dt<=0 or a['creation_filetime']!=b['creation_filetime']: raise ValueError('invalid process sample interval')
    cpu=(b['cpu_100ns']-a['cpu_100ns'])/1e7/dt*100
    if cpu<0: raise ValueError('CPU counter regressed')
    rates={k+'_per_s':(b[k]-a[k])/dt for k in ('read_ops','write_ops','other_ops','read_bytes','write_bytes','other_bytes','page_faults')}
    if min(rates.values())<0: raise ValueError('counter regressed')
    return dict(interval_s=dt,cpu_one_core_pct=cpu,cpu_machine_pct=cpu/cores,**rates)

def summarize(rows,cores):
    if not rows:return {'samples':0,'intervals':0}
    ds=[delta(a,b,cores) for a,b in zip(rows,rows[1:])]
    result={'samples':len(rows),'intervals':len(ds),'duration_s':sum(x['interval_s'] for x in ds),'metrics':{}}
    for k in ('working_set_bytes','private_bytes','private_working_set_bytes','peak_working_set_bytes','peak_private_bytes'):
        result['metrics'][k]=stats([x[k] for x in rows if x.get(k) is not None])
    for k in (ds[0] if ds else {}):
        if k!='interval_s':result['metrics'][k]=stats([x[k] for x in ds])
    result['private_bytes_growth']=rows[-1]['private_bytes']-rows[0]['private_bytes']
    if ds:
        result['max_sample_interval_s']=max(x['interval_s'] for x in ds)
        total=result['duration_s']; result['weighted_cpu_machine_pct']=sum(x['cpu_machine_pct']*x['interval_s'] for x in ds)/total
    return result

def inventory(out,exe=None):
    win(); command(out,'power-requests',['powercfg','/requests']); command(out,'power-plan',['powercfg','/getactivescheme']); command(out,'sleep-states',['powercfg','/a']); command(out,'request-overrides',['powercfg','/requestsoverride'])
    ps="Get-CimInstance Win32_OperatingSystem | Select Caption,Version,BuildNumber | ConvertTo-Json; Get-CimInstance Win32_VideoController | Select Name,DriverVersion,CurrentHorizontalResolution,CurrentVerticalResolution,CurrentRefreshRate | ConvertTo-Json; Get-CimInstance Win32_SerialPort | Select DeviceID,Name | ConvertTo-Json"
    command(out,'inventory',['powershell.exe','-NoProfile','-NonInteractive','-Command',ps])
    if exe: command(out,'monitors',[exe,'monitors'])

def gate(a):
    if a.mode not in ('sleep','animation','lock','partial'): return
    if not a.confirm_active or not a.route_evidence: raise SystemExit('Active mode requires --confirm-active and --route-evidence (completed route check JSON).')
    e=json.loads(Path(a.route_evidence).read_text(encoding='utf-8'))
    if not isinstance(e,dict) or not all(e.get(k) is True for k in ('os_sleep_observed','fresh_frames_while_dark','manual_recovery_tested','host_remained_awake','local_console')) or e.get('port')!=a.port or e.get('route')!=a.route or not str(e.get('evidence','')).strip():
        raise SystemExit('Route evidence incomplete or does not match port/route.')
    if a.route=='kvm' and (e.get('kvm_sleep_usb_verified') is not True or e.get('direct_sleep_validated') is not True): raise SystemExit('KVM sleep requires successful direct sleep and separate verified KVM USB route.')
    if not (a.display or a.groups): raise SystemExit('Active mode requires explicit --display or --groups.')
    if a.mode=='lock' and not 1000<=a.lock_ms<=3600000: raise SystemExit('Lock delay must be 1000–3600000 ms.')

def parse_pipe(line):
    f=line.strip().split()
    if len(f)<4 or f[0]!='PS2': return None
    try:
        rec=dict(epoch=int(f[1]),host_tick_ms=int(f[2]),event=f[3])
        if f[3]=='frame':
            if len(f)!=25: return None
            rec.update(state=f[4],gate=int(f[5]),display_ok=bool(int(f[6]))) # no raw radar energies retained
        elif len(f)!=4 or f[3] not in ('attached','lost','hold','resumed'):return None
        return rec
    except ValueError:return None

def recovery(events):
    trials=[]; loss=None; attached=None
    for x in events:
        if x['event']=='lost': loss=x; attached=None
        elif x['event']=='attached': attached=x
        elif x['event']=='frame' and attached:
            t=x['host_tick_ms']-attached['host_tick_ms']
            if t>=0:
                trials.append(dict(attach_to_first_observed_frame_ms=t,loss_to_attach_ms=attached['host_tick_ms']-loss['host_tick_ms'] if loss and attached['host_tick_ms']>=loss['host_tick_ms'] else None,attach_host_tick_ms=attached['host_tick_ms'],first_frame_host_tick_ms=x['host_tick_ms']))
            loss=None;attached=None
    return trials

def run(a):
    win(); gate(a)
    if a.mode not in ('sleep','animation','lock','partial') and (a.display or a.groups):raise SystemExit('Safe modes do not accept display selection.')
    if not all(math.isfinite(v) for v in (a.seconds,a.warmup,a.interval)) or a.seconds<5 or a.warmup<0 or a.interval<.5:raise SystemExit('Need >=5 seconds, warmup >=0, interval >=0.5 seconds.')
    if a.mode=='baseline' and a.telemetry:raise SystemExit('Baseline does not start an agent.')
    if a.mode!='baseline' and (not a.exe or not a.config or not a.port or not re.fullmatch(r'COM[1-9][0-9]*',a.port)):raise SystemExit('Supply --exe, --config, exact uppercase --port COMn.')
    out=newdir(a.out); exe=Path(a.exe).resolve() if a.exe else None; cores=os.cpu_count() or 1
    meta=dict(schema=SCHEMA,started_utc=utc(),mode=a.mode,route=a.route,port=a.port,label=a.label,logical_cpus=cores,windows=platform.version(),python=sys.version,host_boot_clock='GetTickCount64 (PS2); QPC/perf_counter_ns (collector)',requested_seconds=a.seconds,warmup_seconds=a.warmup,interval_seconds=a.interval,telemetry=a.telemetry,source_commit=None,processes={},active_route_evidence=None,complete=False)
    try:meta['source_commit']=S.check_output(['git','rev-parse','HEAD'],text=True,stderr=S.DEVNULL).strip()
    except (OSError,S.CalledProcessError):pass
    if a.route_evidence:meta['active_route_evidence']=json.loads(Path(a.route_evidence).read_text(encoding='utf-8'))
    if exe:meta['exe_sha256']=sha(exe)
    if a.mode!='baseline':
        profile(a.config,out/'profile.conf',changes(a)); meta['profile_sha256']=sha(out/'profile.conf')
        if command(out,'validate',[exe,'validate',out/'profile.conf'])!=0:raise SystemExit('Profile validation failed; see logs.')
    save(out/'manifest.json',meta)
    p=None; samplers={}; rows={}; events=[]; threads=[]; errors=[]; stop=threading.Event()
    try:
        if a.mode!='baseline':
            args=[str(exe),'live',a.port,str(out/'profile.conf')]
            if a.display:args+=['--display',a.display]
            if a.groups:
                gp=Path(a.groups).resolve(); args+=['--display-groups',str(gp)];meta['groups_sha256']=sha(gp)
                if command(out,'display-plan',[exe,'display-plan',out/'profile.conf',gp])!=0:raise RuntimeError('Invalid group plan')
            args+=['--telemetry']; meta['argv']=args
            p=S.Popen(args,stdin=S.PIPE,stdout=S.PIPE,stderr=S.PIPE,creationflags=S.CREATE_NEW_PROCESS_GROUP)
            def reader(pipe,kind):
                with (out/(kind+'.jsonl')).open('w',encoding='utf-8',buffering=1) as fp:
                    for line in iter(pipe.readline,b''):
                        s=line.decode('utf-8',errors='replace').rstrip(); now=CLOCK()
                        x=parse_pipe(s) if kind=='telemetry' else None
                        if x:
                            x.update(receive_qpc_ns=now,utc=utc()); events.append(x); fp.write(json.dumps(x)+'\n')
                        elif kind=='native':fp.write(json.dumps(dict(receive_qpc_ns=now,utc=utc(),line=s))+'\n')
                        elif not s.startswith('PS2 '):fp.write(json.dumps(dict(receive_qpc_ns=now,line=s))+'\n')
            for pipe,kind in ((p.stdout,'telemetry'),(p.stderr,'native')):
                t=threading.Thread(target=reader,args=(pipe,kind),daemon=True); t.start(); threads.append(t)
            if a.telemetry:p.stdin.write(b'S 1\n');p.stdin.flush()
            samplers['agent']=Sampler(p.pid);meta['processes']['agent']=p.pid
        for spec in a.watch:
            name,pid=spec.split('=',1)
            if not re.fullmatch(r'[a-zA-Z0-9_-]+',name) or name in samplers or name=='collector':raise ValueError('invalid/duplicate watch label')
            samplers[name]=Sampler(int(pid));meta['processes'][name]=int(pid)
        # Collector overhead is reported independently, never subtracted from agent CPU.
        samplers['collector']=Sampler(os.getpid());meta['processes']['collector']=os.getpid()
        print(f'Capture {out}; warmup {a.warmup}s, sample {a.seconds}s. Ctrl+C stops via pipe EOF. Physical recovery: normal keyboard/mouse; F9 pauses.')
        save(out/'manifest.json',meta)
        def check():
            if p and p.poll() is not None:raise RuntimeError(f'Agent exited early: {p.returncode}')
        end=time.monotonic()+a.warmup
        while time.monotonic()<end:check();time.sleep(min(.25,max(0,end-time.monotonic())))
        start=time.monotonic();meta['sample_start_qpc_ns']=CLOCK(); save(out/'manifest.json',meta)
        with (out/'samples.jsonl').open('w',encoding='utf-8',buffering=1) as fp:
            i=0
            while True:
                check()
                for name,sampler in samplers.items():
                    x=sampler.read(); x['process']=name;rows.setdefault(name,[]).append(x);fp.write(json.dumps(x)+'\n')
                if time.monotonic()-start>=a.seconds:break
                i+=1;time.sleep(max(0,min(start+i*a.interval,start+a.seconds)-time.monotonic()))
        meta['sample_end_qpc_ns']=CLOCK();meta['complete']=True
        if any((b['qpc_ns']-a0['qpc_ns'])/1e9 > max(3*a.interval, a.interval+2) for v in rows.values() for a0,b in zip(v,v[1:])):
            errors.append('Large sample gap: possible suspend or scheduler stall; do not use as steady-state measurement.');meta['complete']=False
    except KeyboardInterrupt:errors.append('operator interrupted capture')
    except Exception as e:errors.append(repr(e))
    finally:
        if p:
            try:p.stdin.close() # existing bridge posts WM_CLOSE and releases display/power actions
            except OSError:pass
            try:meta['agent_exit_code']=p.wait(timeout=10)
            except S.TimeoutExpired:
                errors.append(f'Agent PID {p.pid} did not exit on EOF. No forced kill; wake manually, pause or close after recovery.');meta['complete']=False
            if meta.get('agent_exit_code')!=0:meta['complete']=False
            for t in threads:t.join(timeout=1)
        for sampler in samplers.values():sampler.close()
        meta['ended_utc']=utc();meta['errors']=errors;save(out/'manifest.json',meta)
        save(out/'summary.json',dict(schema=SCHEMA,complete=meta['complete'],processes={k:summarize(v,cores) for k,v in rows.items()},usb_observed_trials=recovery(events),limitations=['PS2 snapshots are rate-limited/coalesced; no physical wake acknowledgement.','Private bytes are committed memory; private working set uses EX2 or is unavailable.','I/O operations are not CPU wakeups.']))
    if errors:print('\n'.join(errors),file=sys.stderr)
    return 0 if meta['complete'] else 1

def regression(a):
    out=newdir(a.out); exe=Path(a.exe).resolve(); build=Path(a.build).resolve(); root=Path(a.repo).resolve()
    commands=[('ctest',['ctest','--test-dir',build,'-C','Release','--output-on-failure'],root)]
    for config,flag in [('fast','--trace-fade'),('power','--trace-power'),('actions','--trace-actions')]:commands.append(('replay-'+config,[exe,'replay',root/'tests/fixtures/room.replay',root/f'tests/fixtures/{config}.conf',flag],root))
    if a.desktop:
        commands += [('cargo-test',['cargo','test','--locked'],root/'desktop'),('desktop-self-test',[Path(a.desktop).resolve(),'--native',exe,'--portable',out/'unused-profile','--self-test','--pipe-fixture',build/'Release/pressense_desktop_pipe_fixture.exe'],root)]
    results={n:command(out,n,c,timeout=1800,cwd=d) for n,c,d in commands};save(out/'regression.json',results);return int(any(v!=0 for v in results.values()))

def trial_summary(a):
    rows=list(csv.DictReader(Path(a.csv).open(encoding='utf-8-sig',newline=''))); groups={}
    for r in rows:
        key=(r['scenario'],r['route'],r['method']); g=groups.setdefault(key,{'counts':{},'latencies_ms':[]})
        status=r['status'];
        if status not in ('pass','fail','blocked','not_run'):raise ValueError('invalid status')
        g['counts'][status]=g['counts'].get(status,0)+1
        if r['latency_ms']:
            v=float(r['latency_ms']);
            if not math.isfinite(v) or v<0 or status!='pass' or not r['evidence']:raise ValueError('latency requires passing evidence and finite nonnegative value')
            g['latencies_ms'].append(v)
    save(a.out,[dict(scenario=k[0],route=k[1],method=k[2],counts=g['counts'],latency_ms=stats(g['latencies_ms'])) for k,g in groups.items()]);return 0

def main():
    p=argparse.ArgumentParser(description=__doc__); sub=p.add_subparsers(dest='cmd',required=True)
    x=sub.add_parser('run');x.add_argument('--out',required=True);x.add_argument('--mode',choices=['baseline','idle','requests','sleep','partial','animation','lock'],default='idle');x.add_argument('--exe');x.add_argument('--config');x.add_argument('--port');x.add_argument('--route',choices=['direct','kvm'],default='direct');x.add_argument('--label',default='');x.add_argument('--seconds',type=float,default=300);x.add_argument('--warmup',type=float,default=60);x.add_argument('--interval',type=float,default=2);x.add_argument('--watch',action='append',default=[],metavar='LABEL=PID');x.add_argument('--telemetry',action='store_true');x.add_argument('--request',choices=['display','system','both'],default='both');x.add_argument('--absence-ms',type=int);x.add_argument('--lock-ms',type=int,default=30000);x.add_argument('--animation',choices=['linear','ease','crt','spiral','wave','flicker','dissolve'],default='linear');x.add_argument('--confirm-active',action='store_true');x.add_argument('--route-evidence');g=x.add_mutually_exclusive_group();g.add_argument('--display');g.add_argument('--groups');x.set_defaults(fn=run)
    x=sub.add_parser('inventory');x.add_argument('--out',required=True);x.add_argument('--exe');x.set_defaults(fn=lambda a:inventory(newdir(a.out),a.exe) or 0)
    x=sub.add_parser('probe');x.add_argument('--out',required=True);x.add_argument('--exe',required=True);x.add_argument('--display',required=True);x.set_defaults(fn=lambda a:0 if command(newdir(a.out),'read-only-probe',[a.exe,'probe',a.display])==0 else 1)
    x=sub.add_parser('snapshot');x.add_argument('--out',required=True);x.add_argument('--label',required=True);x.add_argument('--delay',type=float,default=0);x.set_defaults(fn=lambda a:(win(),time.sleep(a.delay),command(newdir(a.out),'requests-'+re.sub(r'[^A-Za-z0-9_-]','_',a.label),['powercfg','/requests']))[-1] != 0)
    x=sub.add_parser('regression');x.add_argument('--out',required=True);x.add_argument('--repo',default='.');x.add_argument('--build',required=True);x.add_argument('--exe',required=True);x.add_argument('--desktop');x.set_defaults(fn=regression)
    x=sub.add_parser('summarize-trials');x.add_argument('--csv',required=True);x.add_argument('--out',required=True);x.set_defaults(fn=trial_summary)
    a=p.parse_args();return a.fn(a)
if __name__=='__main__':sys.exit(main())
