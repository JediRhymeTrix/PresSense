"""Summarize opt-in QPC timing records (not physical latency)."""
import argparse,json,collections
from pathlib import Path
from bench import stats,save

def analyze(path):
    spans=[];invalid=0
    for line in Path(path).read_text(encoding='utf-8').splitlines():
        s=json.loads(line).get('line','').split()
        if not s or s[0]!='PSBENCH':continue
        try:
            if len(s)!=5:raise ValueError()
            start,end,f=map(int,s[2:]); assert f>0 and end>=start
            spans.append((s[1],start,end,f))
        except (ValueError,AssertionError):invalid+=1
    if len({x[3] for x in spans})>1:raise ValueError('Mixed QPC frequencies; analyze one host/run.')
    durations=collections.defaultdict(list);attach=None;first=[];wake=[]
    frames=[x for x in spans if x[0]=='valid_frame']
    for k,s,e,f in sorted(spans,key=lambda x:x[1]):
        durations[k].append((e-s)*1000/f)
        if k=='usb_attached':attach=s
        elif k=='usb_release':attach=None
        elif k=='valid_frame' and attach is not None:
            first.append((s-attach)*1000/f);attach=None
        elif k=='wake_api':
            # A synchronous wake nested within processing a valid frame can be attributed
            # to that host frame. Tick/USB/session wake has no such parent.
            parent=next((x for x in reversed(frames) if x[1]<=s and x[2]>=e),None)
            if parent:wake.append((s-parent[1])*1000/f)
    return {'complete_records':len(spans),'malformed_records':invalid,'api_or_scope_duration_ms':{k:stats(v) for k,v in durations.items()},'attach_to_first_valid_host_frame_ms':stats(first),'valid_frame_to_nested_wake_dispatch_ms':stats(wake),'notes':['Synchronous instrumentation perturbs scheduling; do not use for performance baseline.','Read dispatch scope includes read completion and feed; not hardware interrupt latency.','Shade API duration does not prove DWM composition or visible pixels.','Frame-to-wake covers nested frame only; not sensor detection or return dwell.']}
if __name__=='__main__':
    p=argparse.ArgumentParser();p.add_argument('input');p.add_argument('output');a=p.parse_args();save(a.output,analyze(a.input))
