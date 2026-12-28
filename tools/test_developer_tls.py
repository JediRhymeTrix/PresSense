#!/usr/bin/env python3
"""Exercise real TLS and certificate checks on disposable loopback only."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--openssl", default="openssl")
    parser.add_argument("--target-dir", default="build/developer-events/private-transport-target")
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]

    with tempfile.TemporaryDirectory(prefix="pressense-local-tls-") as directory:
        d = Path(directory)
        def openssl(*parts):
            subprocess.run([args.openssl, *parts], cwd=d, check=True, stdout=subprocess.DEVNULL)

        openssl("req", "-new", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                "-nodes", "-days", "1", "-keyout", "root.key", "-out", "root.pem",
                "-subj", "/CN=PresSense Private Test Root",
                "-addext", "basicConstraints=critical,CA:TRUE",
                "-addext", "keyUsage=critical,keyCertSign,cRLSign")
        openssl("req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                "-nodes", "-keyout", "leaf.key", "-out", "leaf.csr", "-subj", "/CN=hook.example.net")
        (d / "leaf.ext").write_text(
            "basicConstraints=critical,CA:FALSE\n"
            "keyUsage=critical,digitalSignature\n"
            "extendedKeyUsage=serverAuth\n"
            "subjectAltName=DNS:hook.example.net\n", encoding="ascii")
        openssl("x509", "-req", "-in", "leaf.csr", "-CA", "root.pem", "-CAkey", "root.key",
                "-CAcreateserial", "-days", "1", "-extfile", "leaf.ext", "-outform", "DER", "-out", "leaf.der")
        openssl("x509", "-in", "root.pem", "-outform", "DER", "-out", "root.der")
        openssl("pkcs8", "-topk8", "-nocrypt", "-in", "leaf.key", "-outform", "DER", "-out", "leaf-key.der")
        subprocess.run([
            "cargo", "test", "--locked", "--offline", "-j", "2", "--manifest-path", "desktop/Cargo.toml",
            "--target-dir", args.target_dir, "--features", "developer-webhooks-transport", "--bin", "pressense-desktop",
            "pinned_local_tls_preserves_sni_fails_closed_and_never_posts_untrusted", "--", "--ignored",
        ], cwd=root, env={**os.environ, "PRESSENSE_LOCAL_TLS_FIXTURE": str(d), "CARGO_PROFILE_TEST_DEBUG": "0"}, check=True)

if __name__ == "__main__":
    main()
