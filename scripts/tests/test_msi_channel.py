"""The Windows Installer servicing channel's packaging rules (ADR 0418).

Runs anywhere: it authors the WiX sources and the patch feed without WiX,
SignTool or Windows, and checks them against the Rust updater's constants.
"""
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
RUST = (ROOT / 'src/muster/crates/muster-app-core/src/desktop_update/msi.rs').read_text(encoding='utf-8')
INSTALL_SCRIPT = ROOT / 'src/native/windows/installer/Install-MsiChannel.ps1'


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, ROOT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


build = load('build_msi', 'src/native/windows/installer/build-msi.py')
feed = load('msi_feed', 'src/muster/deploy/desktop/msi-feed.py')


def rust_constant(name):
    return re.search(rf'pub const {name}: &str = r?"([^"]+)";', RUST)[1]


class Payload:
    FILES = ('Muster.exe', 'musterd.exe', 'muster-tun.exe', 'muster-stream-host.exe',
             'dev.linsheng.muster.browser.json', 'cli/muster.exe')

    def __init__(self, directory, version):
        self.stage = Path(directory) / version
        files, sizes = {}, {}
        for name in self.FILES:
            path = self.stage / 'payload' / name
            path.parent.mkdir(parents=True, exist_ok=True)
            data = f'{name} {version}'.encode()
            path.write_bytes(data)
            files[name] = hashlib.sha256(data).hexdigest()
            sizes[name] = len(data)
        self.release = dict(version=version, files=files, sizes=sizes)
        self.certificate = Path(directory) / 'publisher.cer'
        self.certificate.write_bytes(b'public certificate')


class MsiAuthoringTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def product(self, version='1.6.0', baseline=None):
        payload = Payload(self.tmp.name, version)
        root = build.package(payload.stage, payload.certificate, payload.release, baseline)
        return root, root.find('Product')

    # build-msi.py writes the WiX namespace as the root's default xmlns, so
    # the tree's tags carry no namespace.
    def find(self, root, tag, **attributes):
        return [e for e in root.iter(tag)
                if all(e.get(k) == v for k, v in attributes.items())]

    def test_the_updater_and_the_package_name_the_same_product_and_app_component(self):
        root, product = self.product()
        self.assertEqual(product.get('Id'), rust_constant('PRODUCT_CODE'))
        self.assertEqual(feed.PRODUCT, rust_constant('PRODUCT_CODE'))
        app = self.find(root, 'File', Name='Muster.exe')[0]
        component = [c for c in root.iter('Component') if app in list(c)][0]
        self.assertEqual(component.get('Guid'), rust_constant('APP_COMPONENT'))
        self.assertEqual(build.STATE_KEY, rust_constant('STATE_KEY'))
        self.assertEqual(rust_constant('FEED'), feed.FEED)

    def test_component_identities_are_stable_across_releases(self):
        first = {c.get('Id'): c.get('Guid') for c in self.find(self.product('1.6.0')[0], 'Component')}
        later = {c.get('Id'): c.get('Guid') for c in self.find(self.product('1.6.5', '1.6.0')[0], 'Component')}
        self.assertEqual(first, later)
        self.assertEqual(len(set(first.values())), len(first))

    def test_the_baseline_registers_the_patch_signer_and_records_itself(self):
        root, product = self.product('1.6.0')
        self.assertEqual(len(self.find(root, 'DigitalCertificate', Id='MusterPublisher')), 1)
        self.assertEqual(self.find(root, 'Package')[0].get('InstallScope'), 'perMachine')
        self.assertEqual(self.find(root, 'Property', Id='MUSTERBASELINE')[0].get('Value'), '1.6.0')
        # A patch target keeps the baseline value, so the patch leaves it alone.
        patched = self.product('1.6.5', '1.6.0')[0]
        self.assertEqual(self.find(patched, 'Property', Id='MUSTERBASELINE')[0].get('Value'), '1.6.0')
        state = self.find(root, 'RegistryValue', Key=build.STATE_KEY, Name='Baseline')[0]
        self.assertEqual(state.get('Value'), '[MUSTERBASELINE]')

    def test_the_msi_owns_the_services_so_a_patch_can_stop_and_restart_them(self):
        root, _ = self.product()
        network = self.find(root, 'ServiceInstall', Name='MusterNetwork')[0]
        self.assertEqual(network.get('Arguments'), '--service [MUSTERNODESID]')
        self.assertEqual(network.get('Start'), 'demand')
        self.assertIsNone(network.get('Account'))  # LocalSystem
        self.assertIn('(A;;LCRP;;;[MUSTERNODESID])', self.find(network, 'PermissionEx')[0].get('Sddl'))
        stream = self.find(root, 'ServiceInstall', Name='MusterStream')[0]
        self.assertEqual(stream.get('Start'), 'auto')
        # No MsiServiceConfig (CNDL1150): the administrator script sets the SID type.
        self.assertEqual(self.find(root, 'ServiceConfig'), [])
        script = INSTALL_SCRIPT.read_text(encoding='utf-8')
        self.assertRegex(script, r"'sc\.exe'\) sidtype MusterStream unrestricted")
        self.assertLess(script.index('sidtype MusterStream'), script.index('Restart-Service -Name MusterStream'))
        controls = {c.get('Name'): c for c in self.find(root, 'ServiceControl')}
        self.assertEqual(controls['MusterNetwork'].get('Stop'), 'both')
        self.assertIsNone(controls['MusterNetwork'].get('Start'))  # the daemon starts it on demand
        self.assertEqual(controls['MusterStream'].get('Start'), 'install')
        for control in controls.values():
            self.assertEqual((control.get('Remove'), control.get('Wait')), ('uninstall', 'yes'))
        # Each service is in the component of its own executable.
        for service, exe in (('MusterNetwork', 'muster-tun.exe'), ('MusterStream', 'muster-stream-host.exe')):
            component = [c for c in root.iter('Component')
                         if any(s.get('Name') == service for s in c.iter('ServiceInstall'))][0]
            self.assertEqual(component.find('File').get('Name'), exe)

    def test_components_keep_per_user_and_per_machine_data_apart(self):
        # ICE43/ICE57: a non-advertised shortcut sits alone with an HKCU key path,
        # and nothing else is keyed in HKCU.
        root, _ = self.product()
        for component in root.iter('Component'):
            keys = [e for e in component if e.get('KeyPath') == 'yes']
            self.assertEqual(len(keys), 1, component.get('Id'))
            per_user = keys[0].get('Root') == 'HKCU'
            self.assertEqual(bool(self.find(component, 'Shortcut')), per_user, component.get('Id'))
            if per_user:
                self.assertEqual([e.tag for e in component], ['RegistryValue', 'Shortcut'])
        shortcut = self.find(root, 'Shortcut', Id='MusterShortcut')[0]
        self.assertEqual((shortcut.get('Directory'), shortcut.get('Target'), shortcut.get('WorkingDirectory')),
                         ('ProgramMenuFolder', '[Managed]Muster.exe', 'Managed'))
        self.assertIsNone(shortcut.get('Advertise'))
        menu = self.find(root, 'Directory', Id='ProgramMenuFolder')[0]
        self.assertIn(shortcut, list(menu.iter('Shortcut')))

    def test_file_references_stay_inside_their_component(self):
        # ICE69: [#file] in a formatted value names a file of the same component.
        root, _ = self.product()
        for component in root.iter('Component'):
            own = {f.get('Id') for f in component.iter('File')}
            for element in component.iter():
                for value in element.attrib.values():
                    for reference in re.findall(r'\[#([^\]]+)\]', value):
                        self.assertIn(reference, own, f"{component.get('Id')}: {value}")
        host = self.find(root, 'RegistryValue', Key=build.BROWSER_HOST)[0]
        manifest = self.find(root, 'File', Name=build.BROWSER_MANIFEST)[0]
        self.assertEqual(host.get('Value'), f"[#{manifest.get('Id')}]")
        self.assertEqual(host.get('Root'), 'HKLM')

    def test_the_enrolled_account_is_required_once_and_remembered(self):
        root, _ = self.product()
        node = self.find(root, 'Property', Id='MUSTERNODESID')[0]
        self.assertEqual(node.get('Secure'), 'yes')
        self.assertEqual(self.find(node, 'RegistrySearch')[0].get('Name'), 'NodeSid')
        self.assertEqual(self.find(root, 'Condition')[0].text, 'Installed OR MUSTERNODESID')

    def test_a_new_baseline_replaces_the_installed_one(self):
        # Baselines share the product code, so msiexec /i over an installed
        # one fails with 1638: the script uninstalls it first, after checking
        # the new MSI's signature.
        script = INSTALL_SCRIPT.read_text(encoding='utf-8')
        self.assertIn(f"$product = '{build.PRODUCT}'", script)
        signature = script.index('Get-AuthenticodeSignature')
        remove = script.index("'/x ' + $product")
        install = script.index("'/i \"'")
        self.assertLess(signature, remove)
        self.assertLess(remove, install)
        self.assertIn('-notin 0, 1605, 3010', script)
        # A reinstall keeps the enrolled account.
        self.assertIn('-ne $nodeSid', script)

    def test_the_patch_family_covers_every_component(self):
        root, product = self.product('1.6.5', '1.6.0')
        patch = build.patch('1.6.5', product)
        # Each patch targets the baseline, not the version an earlier patch
        # installed, so a second cumulative patch still validates.
        self.assertEqual(self.find(patch, 'Patch')[0].get('MinorUpdateTargetRTM'), 'yes')
        family = self.find(patch, 'PatchFamily')[0]
        self.assertEqual((family.get('ProductCode'), family.get('Version'), family.get('Supersede')),
                         (build.PRODUCT, '1.6.5.0', 'yes'))
        refs = {r.get('Id') for r in self.find(patch, 'ComponentRef')}
        self.assertEqual(refs, {c.get('Id') for c in self.find(root, 'Component')})
        self.assertEqual(build.patch_name('1.6.5', '1.6.0'), 'Muster-1.6.5-from-1.6.0-x64.msp')

    def test_a_release_without_its_services_is_refused(self):
        payload = Payload(self.tmp.name, '1.6.0')
        del payload.release['files']['muster-tun.exe'], payload.release['sizes']['muster-tun.exe']
        with self.assertRaises(ValueError):
            build.package(payload.stage, payload.certificate, payload.release)


class PatchFeedTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)

    def patch(self, version, baseline, signed=True):
        stream = feed.SIGNATURE_STREAM if signed else b''
        path = self.dir / build.patch_name(version, baseline)
        path.write_bytes(feed.COMPOUND + b'\0' * 64 + stream + f'{version}<-{baseline}'.encode())
        return path

    def test_writes_one_entry_per_signed_baseline_patch(self):
        first, second = self.patch('1.6.5', '1.6.0'), self.patch('1.6.5', '1.6.2')
        self.patch('1.6.4', '1.6.0')  # an older release's patch is not listed
        written = feed.write(self.dir, '1.6.5')
        on_disk = json.loads((self.dir / feed.FEED).read_text(encoding='utf-8'))
        self.assertEqual(written, on_disk)
        self.assertEqual(set(on_disk), {'product_code', 'version', 'patches'})
        self.assertEqual([p['baseline'] for p in on_disk['patches']], ['1.6.0', '1.6.2'])
        self.assertEqual(on_disk['patches'][0]['sha256'], hashlib.sha256(first.read_bytes()).hexdigest())
        self.assertEqual(on_disk['patches'][1]['size'], second.stat().st_size)

    def test_refuses_an_unsigned_patch(self):
        self.patch('1.6.5', '1.6.0', signed=False)
        with self.assertRaisesRegex(ValueError, 'sign the patch'):
            feed.write(self.dir, '1.6.5')

    def test_a_changed_patch_no_longer_matches_its_feed(self):
        path = self.patch('1.6.5', '1.6.0')
        written = feed.write(self.dir, '1.6.5')
        feed.check(written, self.dir)
        path.write_bytes(path.read_bytes() + b'x')
        with self.assertRaisesRegex(ValueError, 'mismatch'):
            feed.check(written, self.dir)

    def test_signing_binds_the_feed_name_like_the_velopack_feeds(self):
        self.patch('1.6.5', '1.6.0')
        feed.write(self.dir, '1.6.5')
        key = self.dir / 'test-key.pem'
        public = self.dir / 'test-public.pem'
        try:
            subprocess.run(['openssl', 'ecparam', '-name', 'prime256v1', '-genkey', '-noout', '-out', str(key)],
                           check=True, capture_output=True)
            subprocess.run(['openssl', 'ec', '-in', str(key), '-pubout', '-out', str(public)],
                           check=True, capture_output=True)
        except (FileNotFoundError, subprocess.CalledProcessError):
            self.skipTest('openssl unavailable')
        # sign-feed.py verifies against the committed public key, which this
        # test key is not; check its MSI branch accepts the feed and fails
        # only at that final verification.
        result = subprocess.run(['python3', str(ROOT / 'src/muster/deploy/desktop/sign-feed.py'),
                                 str(self.dir / feed.FEED), '--key', str(key)], capture_output=True, text=True)
        self.assertNotIn('unexpected', result.stderr)
        signature = (self.dir / (feed.FEED + '.sig')).read_bytes()
        payload = self.dir / 'payload'
        payload.write_bytes(feed.FEED.encode() + b'\n' + (self.dir / feed.FEED).read_bytes())
        verified = subprocess.run(['openssl', 'dgst', '-sha256', '-verify', str(public), '-signature',
                                   str(self.dir / (feed.FEED + '.sig')), str(payload)], capture_output=True)
        self.assertTrue(signature)
        self.assertEqual(verified.returncode, 0, verified.stderr)


if __name__ == '__main__':
    unittest.main()
