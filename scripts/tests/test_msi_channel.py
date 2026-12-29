"""The Windows Installer servicing channel's packaging rules (ADR 0021).

Runs anywhere: it authors the WiX sources and the MSI feed without WiX,
SignTool or Windows, and checks them against the Rust updater's constants.
"""
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
UPDATER = ROOT / 'src/muster/crates/muster-app-core/src/desktop_update'
RUST = (UPDATER / 'msi.rs').read_text(encoding='utf-8')
INSTALL_SCRIPT = ROOT / 'src/native/windows/installer/Install-MsiChannel.ps1'


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, ROOT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


desktop = load('desktop_version', 'scripts/desktop-version.py')
build = load('build_msi', 'src/native/windows/installer/build-msi.py')
feed = load('msi_feed', 'src/muster/deploy/desktop/msi-feed.py')


def rust_constant(name):
    return re.search(rf'pub const {name}: &str = r?"([^"]+)";', RUST)[1]


class Payload:
    FILES = ('Muster.exe', 'musterd.exe', 'muster-tun.exe', 'muster-stream-host.exe',
             'muster-stream-worker.exe', 'muster-update.exe', 'muster_ffi.dll',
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


class MsiAuthoringTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def product(self, version='1.6.0', configuration='Release'):
        payload = Payload(self.tmp.name, version)
        root = build.package(payload.stage, payload.release, configuration)
        return root, root.find('Product')

    # build-msi.py writes the WiX namespace as the root's default xmlns, so
    # the tree's tags carry no namespace.
    def find(self, root, tag, **attributes):
        return [e for e in root.iter(tag)
                if all(e.get(k) == v for k, v in attributes.items())]

    def test_date_version_preserves_month_day_and_skips_the_validation_build(self):
        history = [desktop.PRE_26_12_13, 'a', 'b', 'c', 'd', 'e', 'f',
                   desktop.INTEGRATION_197, desktop.PRE_197]
        def label(step):
            return desktop.version_string(desktop.product_number(history, 0, step))
        self.assertEqual(label(0), '1.9.7')
        self.assertEqual(desktop.build_number(history, 0, 0), 343)
        self.assertEqual(desktop.build_number(history, 0, 1), 345)
        self.assertEqual(label(1), '26.12.13')
        history.insert(0, 'integration')
        self.assertEqual(label(0), '26.12.13')
        self.assertEqual(label(1), '26.12.13')
        self.assertEqual(desktop.build_number(history, 0, 0), 345)
        self.assertEqual(desktop.build_number(history, 0, 1), 346)
        self.assertEqual(build.installer_version(label(0), 345), '26.12.345')

    def test_fix_after_the_release_record_and_addon(self):
        history = [desktop.RECORD_26_12_25, 'release', desktop.PRE_26_12_25]
        self.assertEqual(desktop.build_number(history, 0, 0), 360)
        history.insert(0, desktop.PRE_FIX_26_12_25)
        self.assertEqual(desktop.build_number(history, 0, 0), 360)
        self.assertEqual(desktop.build_number(history, 0, 1), 361)
        history.insert(0, desktop.PRE_26_12_26)
        self.assertEqual(desktop.build_number(history, 0, 0), 361)
        self.assertEqual(desktop.build_number(history, 0, 1), 362)
        self.assertEqual(desktop.product_number(history, 0, 0), '26.12.25')
        self.assertEqual(desktop.product_number(history, 0, 1), '26.12.26')
        history.insert(0, 'candidate')
        self.assertEqual(desktop.product_number(history, 0, 0), '26.12.26')
        self.assertEqual(desktop.build_number(history, 0, 0), 362)

    def test_stable_261226_follows_the_ota_build(self):
        history = [desktop.PRE_STABLE_26_12_26, 'candidate',
                   desktop.PRE_26_12_26, desktop.PRE_FIX_26_12_25]
        self.assertEqual(desktop.build_number(history, 0, 0), 363)
        self.assertEqual(desktop.build_number(history, 0, 1), 371)
        history.insert(0, 'stable')
        self.assertEqual(desktop.product_number(history, 0, 0), '26.12.26')
        self.assertEqual(desktop.build_number(history, 0, 0), 371)
        self.assertEqual(desktop.build_number(history, 0, 1), 372)
        self.assertEqual(build.installer_version('26.12.26', 371), '26.12.371')

    def test_combined_integration_skips_private_ax_builds(self):
        history = [desktop.PRE_26_12_27, 'ax', 'cua', desktop.PRE_STABLE_26_12_26, desktop.PRE_26_12_26]
        self.assertEqual(desktop.product_number(history, 0, 0), '26.12.26')
        self.assertEqual(desktop.build_number(history, 0, 0), 373)
        self.assertEqual(desktop.build_number(history, 0, 1), 375)
        history.insert(0, 'integration')
        self.assertEqual(desktop.product_number(history, 0, 0), '26.12.27')
        self.assertEqual(desktop.build_number(history, 0, 0), 375)
        self.assertEqual(desktop.build_number(history, 0, 1), 376)

    def test_261228_skips_private_mac_validation_builds(self):
        history = [desktop.PRE_26_12_28, desktop.PRE_STABLE_26_12_27, desktop.PRE_26_12_27]
        self.assertEqual(desktop.product_number(history, 0, 0), '26.12.27')
        self.assertEqual(desktop.build_number(history, 0, 0), 383)
        self.assertEqual(desktop.product_number(history, 0, 1), '26.12.28')
        self.assertEqual(desktop.build_number(history, 0, 1), 398)
        history.insert(0, 'integration')
        self.assertEqual(desktop.product_number(history, 0, 0), '26.12.28')
        self.assertEqual(desktop.build_number(history, 0, 0), 398)
        self.assertEqual(desktop.build_number(history, 0, 1), 399)
        self.assertEqual(build.installer_version('26.12.28', 398), '26.12.398')

    def test_builds_after_the_local_197_release(self):
        self.assertEqual(desktop.build_number(['tag', desktop.PRE_197], 196, 0), 335)
        main = [desktop.INTEGRATION_197, desktop.PRE_197]
        self.assertEqual(desktop.build_number(main, 186, 0), 336)
        self.assertEqual(desktop.build_number(main, 186, 1), 337)
        self.assertEqual(desktop.build_number(['next', *main], 187, 0), 337)

    def test_shared_build_advances_msi_without_changing_product_label(self):
        history = [desktop.PRE_194_RESTAMP, 'old', desktop.PRE_194]
        self.assertEqual(desktop.product_number(history, 167, 0), 195)
        self.assertEqual(desktop.product_number(history, 167, 1), 194)
        history.insert(0, 'release')
        for step in (0, 1):
            product = desktop.version_string(desktop.product_number(history, 168, step))
            self.assertEqual(product, '1.9.4')
            package = build.installer_version(product, 307 + step)
            self.assertEqual(package, f'1.9.{307 + step}')
            self.assertGreater(feed.version(package), feed.version('1.9.6'))
            self.assertEqual(self.product(package)[1].get('Version'), package)
        for invalid in (0, 65536):
            with self.assertRaises(ValueError):
                build.installer_version('1.9.4', invalid)

    def test_the_updater_and_the_package_name_the_same_product_and_app_component(self):
        root, product = self.product()
        self.assertEqual('{' + product.get('UpgradeCode').upper() + '}', rust_constant('UPGRADE_CODE'))
        self.assertEqual(feed.UPGRADE, rust_constant('UPGRADE_CODE'))
        app = self.find(root, 'File', Name='Muster.exe')[0]
        component = [c for c in root.iter('Component') if app in list(c)][0]
        self.assertEqual(component.get('Guid'), rust_constant('APP_COMPONENT'))
        self.assertEqual(build.STATE_KEY, rust_constant('STATE_KEY'))
        self.assertEqual(rust_constant('FEED'), feed.FEED)
        self.assertEqual(rust_constant('TEST_FEED'), feed.TEST_FEED)

    def test_only_removing_muster_turns_test_versions_off(self):
        switch = (UPDATER / 'msi/test_updates.rs').read_text(encoding='utf-8')
        self.assertEqual(re.search(r'AdminSwitch::new\(r"([^"]+)"\)', switch)[1], build.TEST_SWITCH)
        root = self.product()[0]
        action = self.find(root, 'CustomAction', Id='ForgetTestUpdates')[0]
        self.assertEqual(action.get('ExeCommand'), '"[System64Folder]reg.exe" delete '
                         '"HKLM\\SOFTWARE\\Muster\\TestUpdates" /f /reg:64')
        # Usually there is nothing to delete.
        self.assertEqual(action.get('Return'), 'ignore')
        self.assertEqual((action.get('Execute'), action.get('Impersonate')), ('commit', 'no'))
        step = self.find(root, 'Custom', Action='ForgetTestUpdates')[0]
        self.assertEqual(step.text, 'REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE')
        # No package turns it on.
        self.assertFalse([v for v in root.iter('RegistryValue') if build.TEST_SWITCH in v.get('Key')])

    def test_component_identities_are_stable_across_releases(self):
        first = {c.get('Id'): c.get('Guid') for c in self.find(self.product('1.6.0')[0], 'Component')}
        later = {c.get('Id'): c.get('Guid') for c in self.find(self.product('1.6.5')[0], 'Component')}
        self.assertEqual(first, later)
        self.assertEqual(len(set(first.values())), len(first))

    def test_both_profiles_use_one_machine_upgrade_family(self):
        root, product = self.product()
        debug = self.product(configuration='Debug')[1]
        later = self.product('1.6.1')[1]
        self.assertEqual(len({p.get('Id') for p in (product, debug, later)}), 3)
        for p in product, debug, later:
            self.assertEqual(p.get('UpgradeCode'), product.get('UpgradeCode'))
            self.assertEqual(p.find('Package').get('InstallScope'), 'perMachine')
            self.assertEqual(p.find('MajorUpgrade').get('Schedule'), 'afterInstallInitialize')
            self.assertEqual(p.find('Upgrade/UpgradeVersion').get('Property'), 'MUSTERSAMEVERSION')
            state = self.find(p, 'RegistryValue', Key=build.STATE_KEY, Name='ProductCode')[0]
            self.assertEqual(state.get('Value'), '[ProductCode]')
        self.assertEqual(self.find(debug, 'RegistryValue', Name='Configuration')[0].get('Value'), 'Debug')
        self.assertEqual(build.msi_name('1.6.0', 'Debug'), 'Muster-1.6.0-Debug-x64.msi')

    def test_the_msi_owns_the_services_and_protected_cache(self):
        root, _ = self.product()
        update = self.find(root, 'ServiceInstall', Name='MusterUpdate')[0]
        self.assertEqual(update.get('Start'), 'demand')
        self.assertIsNone(update.get('Account'))
        self.assertEqual(update.find('PermissionEx').get('Sddl'), 'D:P(A;;GA;;;SY)(A;;GA;;;BA)')
        folder = self.find(root, 'Directory', Id='UpdateCache')[0]
        acl = folder.find('Component/CreateFolder/PermissionEx').get('Sddl')
        self.assertEqual(acl, 'D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)')
        network = self.find(root, 'ServiceInstall', Name='MusterNetwork')[0]
        self.assertEqual(network.get('Arguments'), '--service [MUSTERNODESID]')
        self.assertEqual(network.get('Start'), 'demand')
        self.assertIsNone(network.get('Account'))  # LocalSystem
        for permission in root.iter('PermissionEx'):
            self.assertNotIn('[', permission.get('Sddl'))
        for action in ('SetUpdateAcl', 'SetNetworkAcl', 'SetCacheAcl'):
            grant = self.find(root, 'CustomAction', Id=action)[0]
            self.assertEqual(grant.get('Execute'), 'deferred')
            self.assertEqual(grant.get('Impersonate'), 'no')
            self.assertEqual(grant.get('Return'), 'check')
            expected = '*[MUSTERNODESID]:(OI)(CI)(RX)' if action == 'SetCacheAcl' else '(A;;LCRP;;;[MUSTERNODESID])'
            self.assertIn(expected, grant.get('ExeCommand'))
        stream = self.find(root, 'ServiceInstall', Name='MusterStream')[0]
        self.assertEqual(stream.get('Start'), 'auto')
        sid = self.find(root, 'CustomAction', Id='SetStreamSid')[0]
        self.assertEqual(sid.get('Execute'), 'deferred')
        self.assertEqual(sid.get('ExeCommand'), '"[System64Folder]sc.exe" sidtype MusterStream unrestricted')
        self.assertEqual(self.find(root, 'Custom', Action='SetStreamSid')[0].get('After'), 'InstallServices')
        controls = {c.get('Name'): c for c in self.find(root, 'ServiceControl')}
        self.assertEqual(controls['MusterNetwork'].get('Stop'), 'both')
        self.assertIsNone(controls['MusterNetwork'].get('Start'))  # the daemon starts it on demand
        self.assertEqual(controls['MusterStream'].get('Start'), 'install')
        for control in controls.values():
            self.assertEqual(control.get('Wait'), 'yes')
            self.assertEqual(control.get('Remove'), 'uninstall' if control.get('Name') == 'MusterUpdate' else 'both')
        # Each service is in the component of its own executable.
        for service, exe in (('MusterUpdate', 'muster-update.exe'), ('MusterNetwork', 'muster-tun.exe'), ('MusterStream', 'muster-stream-host.exe')):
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
        self.assertIn('Installed OR MUSTERNODESID', [c.text for c in root.iter('Condition')])

    def test_bootstrap_verifies_before_install_without_an_uninstall_gap(self):
        script = INSTALL_SCRIPT.read_text(encoding='utf-8')
        install = script.index("'/i \"'")
        self.assertLess(script.index('Get-AuthenticodeSignature'), install)
        self.assertLess(script.index('Local build digest mismatch'), install)
        self.assertNotIn("'/x ", script)
        self.assertIn('-ne $nodeSid', script)

    def test_the_feature_covers_every_component(self):
        root, product = self.product('1.6.5')
        refs = {r.get('Id') for r in product.iter('ComponentRef')}
        self.assertEqual(refs, {c.get('Id') for c in root.iter('Component')})

    def test_a_release_without_its_services_is_refused(self):
        payload = Payload(self.tmp.name, '1.6.0')
        del payload.release['files']['muster-tun.exe'], payload.release['sizes']['muster-tun.exe']
        with self.assertRaises(ValueError):
            build.package(payload.stage, payload.release)


class MsiFeedTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)

    def msi(self, version, signed=True, configuration='Release'):
        stream = feed.SIGNATURE_STREAM if signed else b''
        path = self.dir / build.msi_name(version, configuration)
        path.write_bytes(feed.COMPOUND + b'\0' * 64 + stream + version.encode())
        return path

    def test_feed_contains_only_the_requested_full_release(self):
        self.msi('1.6.5', configuration='Debug')
        self.msi('1.6.4')
        with self.assertRaises(FileNotFoundError):
            feed.write(self.dir, '1.6.5')
        path = self.msi('1.6.5')
        written = feed.write(self.dir, '1.6.5')
        self.assertEqual(written, json.loads((self.dir / feed.FEED).read_bytes()))
        self.assertEqual(written, dict(upgrade_code=feed.UPGRADE, version='1.6.5', file=path.name,
                                      sha256=hashlib.sha256(path.read_bytes()).hexdigest(), size=path.stat().st_size))
        feed.check(written, self.dir)
        path.write_bytes(path.read_bytes() + b'x')
        with self.assertRaisesRegex(ValueError, 'mismatch'):
            feed.check(written, self.dir)

    def test_refuses_an_unsigned_package(self):
        self.msi('1.6.5', signed=False)
        with self.assertRaisesRegex(ValueError, 'sign the MSI'):
            feed.write(self.dir, '1.6.5')

    def test_managed_only_needs_explicit_authorization_at_both_steps(self):
        path = self.msi('1.6.5', signed=False)
        written = feed.write(self.dir, '1.6.5', managed_only=True)
        with self.assertRaisesRegex(ValueError, 'sign the MSI'):
            feed.check(written, self.dir)
        feed.check(written, self.dir, managed_only=True)
        path.write_bytes(path.read_bytes() + b'x')
        with self.assertRaisesRegex(ValueError, 'mismatch'):
            feed.check(written, self.dir, managed_only=True)
        (self.dir / 'local-build.txt').touch()
        with self.assertRaisesRegex(ValueError, 'local runtime'):
            feed.write(self.dir, '1.6.5', managed_only=True)

    def test_the_test_feed_has_its_own_name_and_never_meets_the_release_key(self):
        scripts = ROOT / 'src/muster/deploy/desktop'
        path = self.msi('1.6.5', signed=False)
        tests = self.dir / 'test-versions.txt'
        tests.write_text('# none\n', encoding='utf-8')
        command = [sys.executable, '-X', 'utf8', str(scripts / 'msi-feed.py'), str(self.dir), '--version', '1.6.5',
                   '--test-versions', str(tests)]
        self.assertNotEqual(subprocess.run([*command, '--test', '--managed-only'], capture_output=True).returncode, 0)
        subprocess.run([*command, '--test'], check=True, capture_output=True)
        self.assertFalse((self.dir / feed.FEED).exists())
        written = json.loads((self.dir / feed.TEST_FEED).read_bytes())
        self.assertEqual(written, feed.entry(self.dir, '1.6.5', managed_only=True))
        # The release key signs no test feed: refused before the key is read.
        for option in ([], ['--managed-only']):
            result = subprocess.run([sys.executable, str(scripts / 'sign-feed.py'), str(self.dir / feed.TEST_FEED),
                                     '--key', str(self.dir / 'absent.pem'), *option], capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertRegex(result.stderr, 'expected a platform|only to the MSI feed')
        # And the test key's script signs nothing else.
        script = (scripts / 'test-feed.ps1').read_text(encoding='utf-8')
        self.assertIn(f"$feedName = '{feed.TEST_FEED}'", script)
        self.assertNotIn(feed.FEED, script)
        (self.dir / 'local-build.txt').touch()
        with self.assertRaisesRegex(ValueError, 'local runtime'):
            feed.write(self.dir, '1.6.5', test=True)
        self.assertTrue(path.exists())

    def test_every_later_version_is_numbered_above_the_last_test_version(self):
        for version in ('1.6.4', '1.6.5', '1.6.6'):
            self.msi(version)
        digest = feed.entry(self.dir, '1.6.5')['sha256']
        record = self.dir / 'test-versions.txt'
        record.write_text(f'# signed\n1.6.3 {"0" * 64}\n1.6.5 {digest}\n', encoding='utf-8')
        tests = feed.signed_tests(record)
        self.assertEqual(list(tests), ['1.6.3', '1.6.5'])
        for version in ('1.6.4', '1.6.5'):
            with self.assertRaisesRegex(ValueError, 'above test version 1.6.5'):
                feed.write(self.dir, version, tests=tests)
        with self.assertRaisesRegex(ValueError, 'above test version'):
            feed.write(self.dir, '1.6.4', test=True, tests=tests)
        # The same MSI may be signed again, another one under its name never.
        feed.write(self.dir, '1.6.5', test=True, tests=tests)
        with self.assertRaisesRegex(ValueError, 'above test version'):
            feed.write(self.dir, '1.6.5', test=True, tests={'1.6.5': '0' * 64})
        for test in (False, True):
            feed.write(self.dir, '1.6.6', test=test, tests=tests)
        self.assertEqual(desktop.last_test_build(record.read_text(encoding='utf-8')), 5)
        self.assertEqual(desktop.last_test_build('# none\n'), 0)
        # The committed record is readable by both.
        committed = ROOT / desktop.TEST_VERSIONS
        self.assertEqual(committed, feed.TEST_VERSIONS)
        spent = [feed.version(v)[2] for v in feed.signed_tests(committed)]
        self.assertEqual(desktop.last_test_build(committed.read_text(encoding='utf-8')), max(spent, default=0))

    def test_signing_binds_the_feed_name_like_the_velopack_feeds(self):
        self.msi('1.6.5')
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
        result = subprocess.run([sys.executable, str(ROOT / 'src/muster/deploy/desktop/sign-feed.py'),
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
