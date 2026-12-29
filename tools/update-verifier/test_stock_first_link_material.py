"""Offline wire and independence checks. The bundles here are deliberately unsigned fixtures."""
from copy import deepcopy
from unittest import TestCase, main
from unittest.mock import Mock

from initial_alpha_commission_subject import api_path, canonical, MANAGED_TARGET, PROTOCOL, REPO_ID
import stock_first_link_material as m


def specimen():
    pin=lambda c:c*64
    tag="v0.1.999-alpha.1"
    c="a"*40
    a=dict(Name=f"PresSense-{tag}-windows-x64-first-enrollment.zip",SHA256=pin("e"),AssetID=103,Size=200)
    r=dict(Archive=a,Tag=tag,Commit=c,Asset=f"PresSense-{tag}-windows-x64-managed.zip",SHA256=pin("1"),
           IndexSHA256=pin("2"),Target=MANAGED_TARGET,ReleaseID=101,AssetID=102,Size=100)
    b=dict(Release=deepcopy(r),CoreManifest=pin("3"),CompanionManifest=pin("4"),
           Core=list(map(pin,"5678")),Companions=list(map(pin,"9ab")))
    authority=dict(WorkflowCommit=c,Immutable=r,Held=b)
    cdoc=canonical(dict(Protocol=PROTOCOL,RepositoryID=str(REPO_ID),Authority=authority,Issued=90,Expires=301))
    doc=canonical(dict(Build=b,Issued=100,Expires=300))
    raw=dict(commission=cdoc,statement=doc)
    for k in set(m.PAYLOADS)-set(raw):
        raw[k]=m.gomarshal(dict(mediaType="application/vnd.dev.sigstore.bundle.v0.3+json",
                               dsseEnvelope=dict(payload=b"<>&".decode()+k)))+b"\n"
    p=dict(schema="presense-stock-role4-material-v1",source=c,immutable=r,index_asset_id=104,
           core_inventory_sha256=m.digest(b"PS-MANAGED-CATALOG-v1\0"+b"".join(bytes.fromhex(x) for x in b["Core"])),
           payload_sha256={k:m.digest(raw[k]) for k in sorted(raw)},expires=265)
    assets=[]
    for name,given,ident,size in ((r["Asset"],r["SHA256"],102,100),(a["Name"],a["SHA256"],103,200),
                                  ("update-index.json",r["IndexSHA256"],104,99)):
        assets.append(dict(id=ident,name=name,size=size,state="uploaded",digest="sha256:"+given,
                           url="https://api.github.com/"+api_path("/releases/assets/"+str(ident))))
    rows={api_path("/releases/101"):dict(id=101,tag_name=tag,immutable=True,draft=False,prerelease=True,assets=assets),
          api_path("/git/ref/tags/"+tag):dict(ref="refs/tags/"+tag,object=dict(type="commit",sha=c))}
    return p,raw,rows


def prepare(p,raw,rows,clock=lambda:225):
    material=m.gomarshal(p)
    reader=Mock()
    reader.json.side_effect=lambda route:deepcopy(rows[route])
    fetch=Mock(side_effect=lambda key,n:raw[key])
    out=m.prepare_stock_role4(reader,clock,material,m.digest(material),fetch)
    return out,reader,fetch


class Material(TestCase):
    def test_exact_payload_order_and_prefix_no_claimed_timestamp(self):
        p,records,rows=specimen()
        out,reader,fetch=prepare(p,records,rows)
        self.assertEqual(tuple(m._read_json(out.request)),m.REQUEST_ORDER)
        self.assertEqual(m._read_json(out.request)["operation"],m.OPERATION)
        self.assertEqual(out.issuer_statement_sha256,m.digest(records["statement"]))
        self.assertEqual(out.request_sha256,m.digest(out.request))
        self.assertIn(b"\\u003c\\u003e\\u0026",out.request)
        self.assertTrue(out.prefix.endswith(b',"signed_at":'))
        self.assertNotIn(b',"expires":',out.prefix)
        self.assertEqual((out.verified_release_id,out.index_asset_id),(101,104))
        self.assertEqual(fetch.call_count,7)
        self.assertEqual(reader.json.call_count,4)

    def test_wrong_role_original_or_expired(self):
        for case in ("proposed-original", "foreign-index", "digest", "unsigned-root", "expired"):
            with self.subTest(case=case):
                p,payload,rows=specimen()
                clock=lambda:225
                if case=="proposed-original":
                    p["source"]="f"*40
                if case=="foreign-index":
                    p["index_asset_id"]=102
                if case=="digest":
                    payload["archive_bundle"]+=b" "
                if case=="unsigned-root":
                    payload["archive_bundle"]=b'{"mediaType":"fixture","dsseEnvelope":{}}'
                    p["payload_sha256"]["archive_bundle"]=m.digest(payload["archive_bundle"])
                if case=="expired":
                    clock=iter((225,265)).__next__
                with self.assertRaises(ValueError):
                    prepare(p,payload,rows,clock)

    def test_cap_applies_to_actual_go_marshaled_bundle(self):
        p,records,rows=specimen()
        # Each raw less-than is one byte on disk and six bytes in Go's JSON wire.
        template=b'{"mediaType":"application/vnd.dev.sigstore.bundle.v0.3+json","dsseEnvelope":{"payload":"PAYLOAD"}}'
        records["archive_bundle"]=template.replace(b"PAYLOAD",b"<"*(m.MAX_BUNDLE//4))
        self.assertLess(len(records["archive_bundle"]),m.MAX_BUNDLE)
        self.assertGreater(len(m.gomarshal(m._read_json(records["archive_bundle"]))),m.MAX_BUNDLE)
        p["payload_sha256"]["archive_bundle"]=m.digest(records["archive_bundle"])
        with self.assertRaises(ValueError):
            prepare(p,records,rows)

    def test_mutated_live_release_fails_final_readback(self):
        p,raw,rows=specimen()
        root=m.gomarshal(p)
        reader=Mock()
        def read(route):
            return deepcopy(rows[route])
        reader.json.side_effect=read
        def held(k,cap):
            if k=="archive_bundle":
                rows[api_path("/releases/101")]["assets"][2]["id"]=105
            return raw[k]
        with self.assertRaises(ValueError):
            m.prepare_stock_role4(reader,lambda:225,root,m.digest(root),held)

if __name__=="__main__":
    main()
