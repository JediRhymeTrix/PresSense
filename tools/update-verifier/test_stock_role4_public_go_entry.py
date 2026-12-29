"""Replay public Go material measurement through the real entry path, no authority."""
from contextlib import contextmanager
from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from unittest import TestCase, main
from unittest.mock import patch
from zipfile import ZipFile

from hosted_owner_original import sha
import stock_role4_public_go_population as go


def zip_bytes(name, data):
    target = BytesIO()
    with ZipFile(target, "w") as z:
        z.writestr(name, data)
    return target.getvalue()


class PublicGoEntry(TestCase):
    def test_locked_zip_payload_is_expanded_by_actual_population_entry(self):
        package, version = "github.com/google/uuid", "v1.6.0"
        key = f"{package}/@v/{version}"
        leaf = f"{package}@{version}/uuid.go"
        mod = f"module {package}\n".encode()
        src = b"package uuid\n"
        zip_raw = zip_bytes(leaf, src)
        archive = zip_bytes(go.GO_DISTRIBUTION_PREFIX + "bin/go.exe", b"fixture")
        source_sum = go._h1(((leaf, sha(src)),))
        module_sum = go._h1((("go.mod", sha(mod)),))
        lock = (f"{package} {version} {source_sum}\n"
                f"{package} {version}/go.mod {module_sum}\n").encode()
        module_go = b"module example.com/fixture\n"
        marker = source_sum.encode()
        files = {f"cache/download/{key}.mod": [len(mod), sha(mod)],
                 f"cache/download/{key}.zip": [len(zip_raw), sha(zip_raw)],
                 f"cache/download/{key}.ziphash": [len(marker), sha(marker)],
                 leaf: [len(src), sha(src)]}
        modules = go._canonical_inventory("modules", files)
        tools = go._canonical_inventory("go", {"bin/go.exe": [7, sha(b"fixture")]})
        review = SimpleNamespace(go_version=go.GO_VERSION, go_toolchain_archive_sha256=sha(archive),
                                 go_toolchain_projection_sha256=sha(tools), dependencies_sha256=sha(modules),
                                 go_mod_sha256=sha(module_go), go_sum_sha256=sha(lock),
                                 go_exe_sha256=sha(b"fixture"), source="fixture", verifier_source="fixture")
        starts = []
        data = {go.GO_DISTRIBUTION_PATH: archive, "/" + key + ".mod": mod, "/" + key + ".zip": zip_raw}
        raw = {"tools/update-verifier/go.mod": module_go, "tools/update-verifier/go.sum": lock}

        @contextmanager
        def fetch(host, route):
            self.assertEqual(host, go.GO_HOST)
            starts.append(route)
            yield BytesIO(data[route])

        with TemporaryDirectory() as folder, patch.multiple(
                go, GO_DISTRIBUTION_SHA256=sha(archive), GO_DISTRIBUTION_SIZE=len(archive), PUBLIC_INFO_KEYS=frozenset()):
            output = Path(folder).resolve() / "role4-inputs"
            self.assertEqual(go.measure_public_role4_go_inputs(review=review,
                read_raw=lambda name, cap:raw[name], output=output,
                open_approved_public=fetch, current=lambda:True, info_keys=frozenset()), output)
            self.assertEqual((output / "modules" / leaf).read_bytes(), src)
            self.assertEqual((output / "modules" / f"cache/download/{key}.ziphash").read_bytes(), marker)
            self.assertEqual((output / "approval" / "modules-inventory.json").read_bytes(), modules)
        self.assertEqual(starts, [go.GO_DISTRIBUTION_PATH, "/" + key + ".mod", "/" + key + ".zip"])


if __name__ == "__main__":
    main()
