import contextlib
import importlib.util
import io
import json
from pathlib import Path
import plistlib
import socket
import struct
import tempfile
import threading
import unittest

spec = importlib.util.spec_from_file_location('ios_remote_debug', Path(__file__).parents[1] / 'ios-remote-debug.py')
remote = importlib.util.module_from_spec(spec)
spec.loader.exec_module(remote)

UDID = '00000000-000A1B2C3D4E5F60'
TOKEN = 'synthetic-token-0123456789abcdefghijklmnopq'


def read_message(sock):
    length, version, kind, tag = struct.unpack('<IIII', remote.recv_exact(sock, 16))
    return (version, kind, tag), plistlib.loads(remote.recv_exact(sock, length - 16))


def reply(sock, payload, tag):
    body = plistlib.dumps(payload)
    sock.sendall(struct.pack('<IIII', 16 + len(body), 1, 8, tag) + body)


def read_http(sock):
    data = b''
    while b'\r\n\r\n' not in data:
        data += sock.recv(4096)
    head, body = data.split(b'\r\n\r\n', 1)
    lines = head.decode().split('\r\n')
    headers = dict(line.split(': ', 1) for line in lines[1:])
    length = int(headers.get('Content-Length', '0'))
    while len(body) < length:
        body += sock.recv(4096)
    return lines[0], headers, body


class FakeUsbmuxd:
    """Answers ListDevices and Connect, then acts as the runner on the socket."""

    def __init__(self, directory, answer, connect_result=0):
        self.path = str(Path(directory) / 'mux')
        self.answer = answer
        self.connect_result = connect_result
        self.seen = []
        self.server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.server.bind(self.path)
        self.server.listen(4)
        threading.Thread(target=self.loop, daemon=True).start()

    def loop(self):
        while True:
            try:
                sock, _ = self.server.accept()
            except OSError:
                return
            with sock:
                header, message = read_message(sock)
                self.seen.append((header, message))
                if message['MessageType'] == 'ListDevices':
                    reply(sock, {'DeviceList': [
                        {'DeviceID': 3, 'Properties': {'SerialNumber': 'other', 'ConnectionType': 'USB'}},
                        {'DeviceID': 9, 'Properties': {'SerialNumber': UDID, 'ConnectionType': 'Network'}},
                        {'DeviceID': 7, 'Properties': {'SerialNumber': UDID.replace('-', ''), 'ConnectionType': 'USB'}},
                    ]}, header[2])
                    continue
                reply(sock, {'MessageType': 'Result', 'Number': self.connect_result}, header[2])
                if self.connect_result == 0:
                    request = read_http(sock)
                    self.seen.append(request)
                    status, content_type, body = self.answer(request)
                    sock.sendall(f'HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\n'
                                 f'Content-Length: {len(body)}\r\nConnection: close\r\n\r\n'.encode() + body)

    def close(self):
        self.server.close()


def phone_state():
    return dict(udid=UDID, simulator=False, port=47130, token=TOKEN, pid=0, log='', app='dev.example.app')


class UsbmuxTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory(dir='/tmp')
        self.addCleanup(self.directory.cleanup)

    def test_port_goes_to_usbmuxd_in_network_byte_order(self):
        self.assertEqual(remote.network_port(47130), 0x1AB8)
        self.assertEqual(remote.network_port(0x1234), 0x3412)

    def test_requests_reach_the_runner_over_the_wired_connection_with_the_token(self):
        answer = lambda request: (200, 'application/json', json.dumps({'ok': True, 'tapped': True}).encode())
        mux = FakeUsbmuxd(self.directory.name, answer)
        self.addCleanup(mux.close)
        result = remote.Client(phone_state(), mux.path).call('POST', '/tap', {'label': 'Agents'})
        self.assertEqual(result, {'ok': True, 'tapped': True})
        (_, listing), (header, connect), (line, headers, body) = mux.seen
        self.assertEqual(header[:2], (1, 8))
        self.assertEqual(listing['MessageType'], 'ListDevices')
        self.assertEqual(connect, dict(connect, MessageType='Connect', DeviceID=7, PortNumber=0x1AB8))
        self.assertEqual(line, 'POST /tap HTTP/1.1')
        self.assertEqual(headers['Authorization'], 'Bearer ' + TOKEN)
        self.assertEqual(json.loads(body), {'label': 'Agents'})

    def test_screenshots_come_back_as_bytes(self):
        mux = FakeUsbmuxd(self.directory.name, lambda request: (200, 'image/png', b'\x89PNG fixture'))
        self.addCleanup(mux.close)
        self.assertEqual(remote.Client(phone_state(), mux.path).call('GET', '/screenshot'), b'\x89PNG fixture')

    def test_runner_errors_are_failures(self):
        answer = lambda request: (404, 'application/json', b'{"ok": false, "error": "no matching element"}')
        mux = FakeUsbmuxd(self.directory.name, answer)
        self.addCleanup(mux.close)
        with self.assertRaisesRegex(remote.Failure, '404: no matching element'):
            remote.Client(phone_state(), mux.path).call('POST', '/tap', {'label': 'Missing'})

    def test_a_port_nobody_listens_on_is_named(self):
        mux = FakeUsbmuxd(self.directory.name, None, connect_result=3)
        self.addCleanup(mux.close)
        with self.assertRaisesRegex(remote.Failure, 'nothing answers on port 47130'):
            remote.usbmux_connect(UDID, 47130, mux.path)

    def test_an_unknown_device_is_named(self):
        mux = FakeUsbmuxd(self.directory.name, None)
        self.addCleanup(mux.close)
        with self.assertRaisesRegex(remote.Failure, 'does not see 00000000-FFFF'):
            remote.usbmux_device_id('00000000-FFFF', mux.path)


class OutputTests(unittest.TestCase):
    def test_tree_outline_names_types_labels_and_frames(self):
        tree = {'type': 'application', 'label': 'Muster', 'frame': [0, 0, 440, 956], 'children': [
            {'type': 'window', 'frame': [0, 0, 440, 956], 'children': [
                {'type': 'other', 'frame': [0, 0, 440, 956], 'children': [
                    {'type': 'button', 'label': 'Agents', 'selected': True, 'frame': [12.5, 800, 80, 49]},
                ]},
                {'type': 'other', 'identifier': 'composer', 'frame': [0, 700, 440, 80]},
            ]},
            {'type': 'textField', 'value': '搜索', 'focused': True, 'enabled': False, 'frame': [16, 120, 408, 36]},
        ]}
        self.assertEqual(remote.outline(tree), [
            'application label="Muster" [0,0 440x956]',
            '  button label="Agents" selected [12.5,800 80x49]',
            '  other identifier="composer" [0,700 440x80]',
            '  textField value="搜索" focused disabled [16,120 408x36]',
        ])
        self.assertEqual(len(remote.outline(tree, everything=True)), 6)

    def test_commands_become_request_bodies(self):
        calls = []

        class Recorder:
            def call(self, method, path, body=None, timeout=120):
                calls.append((method, path, body))
                return {'ok': True}

        for argv in (['tap', '120', '300'], ['tap', '--label', 'Send', '--type', 'button', '--hold', '1'],
                     ['swipe', '200', '700', '200', '200', '--velocity', '800'],
                     ['type', 'hello', '--identifier', 'composer'], ['type', '你好', '--fast'], ['press', 'home'],
                     ['app', 'launch', '--arg=-UITest'], ['tree', '--app', 'springboard', '--depth', '3', '--json']):
            remote.run(remote.parser().parse_args(argv), Recorder())
        self.assertEqual(calls, [
            ('POST', '/tap', {'x': 120.0, 'y': 300.0}),
            ('POST', '/tap', {'label': 'Send', 'type': 'button', 'hold': 1.0}),
            ('POST', '/swipe', {'from': [200.0, 700.0], 'to': [200.0, 200.0], 'hold': 0.05, 'velocity': 800.0}),
            ('POST', '/type', {'identifier': 'composer', 'text': 'hello'}),
            ('POST', '/type', {'text': '你好', 'fast': True}),
            ('POST', '/press', {'button': 'home'}),
            ('POST', '/app', {'action': 'launch', 'arguments': ['-UITest']}),
            ('GET', '/tree?app=springboard&depth=3', None),
        ])

    def test_device_goes_before_or_after_the_command(self):
        for argv in (['--device', UDID, 'start', '--products', 'p'], ['start', '--device', UDID, '--products', 'p'],
                     ['--device', 'other', 'tap', '--device', UDID, '1', '2']):
            self.assertEqual(remote.parser().parse_args(argv).device, UDID)
        self.assertIsNone(remote.parser().parse_args(['status']).device)

    def test_jpeg_quality_is_a_fraction(self):
        for quality in ('0', '70', '1.5'):
            with contextlib.redirect_stderr(io.StringIO()) as err:
                self.assertEqual(remote.main(['--device', UDID, 'screenshot', 'shot.jpg', '--jpeg', quality]), 1)
            self.assertIn('0.05 to 1', err.getvalue())

    def test_state_files_are_private(self):
        with tempfile.TemporaryDirectory() as directory:
            original = remote.STATE
            remote.STATE = Path(directory) / 'state'
            try:
                remote.save_state(phone_state())
                path = remote.state_path(UDID)
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
                self.assertEqual(remote.STATE.stat().st_mode & 0o777, 0o700)
                self.assertEqual(remote.load_state()['token'], TOKEN)
            finally:
                remote.STATE = original


if __name__ == '__main__':
    unittest.main()
