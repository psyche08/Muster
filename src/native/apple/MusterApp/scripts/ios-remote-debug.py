#!/usr/bin/env python3
"""Screenshots and input for the installed Muster iOS app (ADR 0396).

The MusterRemoteDebug runner is an XCUITest bundle that serves HTTP on the
phone's 127.0.0.1 and drives the app with the release bundle id. Build it
once, then start it on a phone (reached through usbmuxd, by cable or Wi-Fi
sync) or a simulator:

    xcodebuild build-for-testing -project Muster.xcodeproj \\
        -scheme MusterRemoteDebug -destination generic/platform=iOS \\
        -derivedDataPath /tmp/remote-debug -allowProvisioningUpdates
    ios-remote-debug.py start --device UDID --products /tmp/remote-debug/Build/Products
    ios-remote-debug.py screenshot shot.png
    ios-remote-debug.py tree
    ios-remote-debug.py tap --label Agents
    ios-remote-debug.py stop

Coordinates are screen points: screenshot pixels divided by the scale that
`status` reports. Each start makes a new token; it stays in a 0600 file under
~/Library/Caches/muster-remote-debug and in the runner's environment only.
"""
import argparse
import http.client
import json
import os
from pathlib import Path
import plistlib
import secrets
import signal
import socket
import struct
import subprocess
import sys
import time
import urllib.parse

DEFAULT_PORT = 47130
DEFAULT_APP = 'dev.linsheng.muster'
STATE = Path.home() / 'Library' / 'Caches' / 'muster-remote-debug'
USBMUXD = '/var/run/usbmuxd'
ONLY_TESTING = 'MusterRemoteDebug/RemoteDebugTests/testServe'


class Failure(Exception):
    pass


# usbmuxd speaks length-prefixed property lists; after a successful Connect
# the same socket is a byte stream to the device port.

def recv_exact(sock, count):
    data = b''
    while len(data) < count:
        chunk = sock.recv(count - len(data))
        if not chunk:
            raise Failure('usbmuxd closed the connection')
        data += chunk
    return data


def usbmux_message(payload, tag=1):
    body = plistlib.dumps(payload)
    return struct.pack('<IIII', 16 + len(body), 1, 8, tag) + body


def usbmux_read(sock):
    length, version, kind, _ = struct.unpack('<IIII', recv_exact(sock, 16))
    if version != 1 or kind != 8 or length < 16:
        raise Failure('unexpected reply from usbmuxd')
    return plistlib.loads(recv_exact(sock, length - 16))


def usbmux_request(payload, path):
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.settimeout(10)
    try:
        sock.connect(path)
        sock.sendall(usbmux_message(dict(payload, ClientVersionString='muster-remote-debug',
                                         ProgName='muster-remote-debug')))
        return sock, usbmux_read(sock)
    except BaseException:
        sock.close()
        raise


def same_device(a, b):
    return a.replace('-', '').lower() == b.replace('-', '').lower()


def usbmux_device_id(udid, path=USBMUXD):
    sock, reply = usbmux_request({'MessageType': 'ListDevices'}, path)
    sock.close()
    devices = [d for d in reply.get('DeviceList', [])
               if same_device(d.get('Properties', {}).get('SerialNumber', ''), udid)]
    if not devices:
        raise Failure(f'usbmuxd does not see {udid}: connect it by cable (or turn on Wi-Fi sync) and unlock it')
    devices.sort(key=lambda d: d['Properties'].get('ConnectionType') != 'USB')
    return devices[0]['DeviceID']


def network_port(port):
    return ((port & 0xff) << 8) | (port >> 8)


def usbmux_connect(udid, port, path=USBMUXD):
    device = usbmux_device_id(udid, path)
    sock, reply = usbmux_request({'MessageType': 'Connect', 'DeviceID': device,
                                  'PortNumber': network_port(port)}, path)
    if reply.get('MessageType') != 'Result' or reply.get('Number') != 0:
        sock.close()
        raise Failure(f'nothing answers on port {port} of the phone (usbmuxd result {reply.get("Number")})')
    return sock


class Connection(http.client.HTTPConnection):
    def __init__(self, opener, timeout):
        super().__init__('127.0.0.1', timeout=timeout)
        self.opener = opener

    def connect(self):
        self.sock = self.opener()
        self.sock.settimeout(self.timeout)


class Client:
    def __init__(self, state, usbmuxd=USBMUXD):
        self.state = state
        self.usbmuxd = usbmuxd

    def open(self):
        port = self.state['port']
        if self.state['simulator']:
            return socket.create_connection(('127.0.0.1', port), timeout=10)
        return usbmux_connect(self.state['udid'], port, self.usbmuxd)

    def call(self, method, path, body=None, timeout=120):
        connection = Connection(self.open, timeout)
        headers = {'Authorization': 'Bearer ' + self.state['token']}
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            headers['Content-Type'] = 'application/json'
        try:
            connection.request(method, path, body=data, headers=headers)
            response = connection.getresponse()
            payload = response.read()
        finally:
            connection.close()
        if (response.getheader('Content-Type') or '').startswith('application/json'):
            value = json.loads(payload)
            if response.status != 200 or not value.get('ok', False):
                raise Failure(f'{response.status}: {value.get("error", "failed")}')
            return value
        if response.status != 200:
            raise Failure(f'{response.status}: {payload[:200]!r}')
        return payload


# Runner sessions

def state_path(udid):
    return STATE / f'{udid}.json'


def load_state(udid=None):
    if udid:
        path = state_path(udid)
        if not path.exists():
            raise Failure(f'no runner started for {udid}')
    else:
        paths = sorted(STATE.glob('*.json')) if STATE.exists() else []
        if not paths:
            raise Failure('no runner started; run: start --device UDID --products DIR')
        if len(paths) > 1:
            raise Failure('several runners are started; pass --device')
        path = paths[0]
    return json.loads(path.read_text())


def save_state(state):
    STATE.mkdir(parents=True, exist_ok=True)
    os.chmod(STATE, 0o700)
    path = state_path(state['udid'])
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, 'w') as file:
        json.dump(state, file)


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    command = subprocess.run(['ps', '-p', str(pid), '-o', 'command='], capture_output=True, text=True).stdout
    return 'xcodebuild' in command


def is_simulator(udid):
    listing = subprocess.run(['xcrun', 'simctl', 'list', 'devices', '-j'], capture_output=True, text=True)
    if listing.returncode != 0:
        return False
    devices = json.loads(listing.stdout).get('devices', {})
    return any(same_device(d.get('udid', ''), udid) for group in devices.values() for d in group)


def find_xctestrun(args, simulator):
    if args.xctestrun:
        return Path(args.xctestrun)
    if not args.products:
        raise Failure('pass --products (the build-for-testing Build/Products directory) or --xctestrun')
    platform = 'iphonesimulator' if simulator else 'iphoneos'
    found = sorted(Path(args.products).glob(f'MusterRemoteDebug_*{platform}*.xctestrun'), key=lambda p: p.stat().st_mtime)
    if not found:
        raise Failure(f'no MusterRemoteDebug .xctestrun for {platform} in {args.products}; build the scheme with build-for-testing')
    return found[-1]


def tail(path, lines=30):
    try:
        return '\n'.join(path.read_text(errors='replace').splitlines()[-lines:])
    except OSError:
        return ''


def start(args):
    if state_path(args.device).exists():
        old = load_state(args.device)
        if alive(old['pid']):
            raise Failure(f'a runner is already started for {args.device}; stop it first')
        state_path(args.device).unlink()
    simulator = is_simulator(args.device)
    xctestrun = find_xctestrun(args, simulator)
    token = secrets.token_urlsafe(32)
    STATE.mkdir(parents=True, exist_ok=True)
    os.chmod(STATE, 0o700)
    log = STATE / f'{args.device}.log'
    environment = dict(os.environ,
                       TEST_RUNNER_MUSTER_REMOTE_DEBUG_TOKEN=token,
                       TEST_RUNNER_MUSTER_REMOTE_DEBUG_PORT=str(args.port),
                       TEST_RUNNER_MUSTER_REMOTE_DEBUG_APP=args.app)
    command = ['xcrun', 'xcodebuild', 'test-without-building', '-xctestrun', str(xctestrun),
               '-destination', f'id={args.device}', f'-only-testing:{ONLY_TESTING}']
    with open(log, 'wb') as output:
        process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT,
                                   env=environment, start_new_session=True)
    state = dict(udid=args.device, simulator=simulator, port=args.port, app=args.app, token=token,
                 pid=process.pid, log=str(log), xctestrun=str(xctestrun))
    save_state(state)
    client = Client(state)
    deadline = time.monotonic() + args.wait
    while time.monotonic() < deadline:
        if process.poll() is not None:
            state_path(args.device).unlink(missing_ok=True)
            raise Failure(f'xcodebuild exited with {process.returncode}; last lines of {log}:\n{tail(log)}')
        try:
            status = client.call('GET', '/status', timeout=15)
            print(json.dumps(status, ensure_ascii=False))
            return
        except (Failure, OSError, http.client.HTTPException):
            time.sleep(2)
    stop_process(process.pid)
    state_path(args.device).unlink(missing_ok=True)
    raise Failure(f'the runner did not answer within {args.wait}s; is the phone unlocked? See {log}')


def stop_process(pid, wait=60):
    deadline = time.monotonic() + wait
    while time.monotonic() < deadline and alive(pid):
        time.sleep(1)
    if alive(pid):
        os.killpg(pid, signal.SIGTERM)


def stop(args):
    state = load_state(args.device)
    try:
        Client(state).call('POST', '/stop', {}, timeout=15)
    except (Failure, OSError, http.client.HTTPException) as error:
        print(f'stop request failed ({error}); ending xcodebuild', file=sys.stderr)
        if alive(state['pid']):
            os.killpg(state['pid'], signal.SIGTERM)
    stop_process(state['pid'])
    state_path(state['udid']).unlink(missing_ok=True)
    print(json.dumps({'stopped': state['udid'], 'log': state['log']}))


# Requests

def selector(args):
    body = {}
    for key in ('label', 'identifier', 'contains', 'type', 'index', 'timeout', 'app'):
        value = getattr(args, key, None)
        if value is not None:
            body[key] = value
    return body


ANONYMOUS = ('other', 'group', 'window')
NAMES = ('identifier', 'label', 'title', 'value')


def outline(node, depth=0, lines=None, everything=False):
    """One line per element. Unnamed containers are left out, and their
    children move up, unless everything is set."""
    lines = [] if lines is None else lines
    if not everything and node['type'] in ANONYMOUS and not any(key in node for key in NAMES):
        for child in node.get('children', []):
            outline(child, depth, lines, everything)
        return lines
    words = [node['type']]
    for key in NAMES:
        if key in node:
            words.append(f'{key}={json.dumps(node[key], ensure_ascii=False)}')
    for flag in ('focused', 'selected'):
        if node.get(flag):
            words.append(flag)
    if node.get('enabled') is False:
        words.append('disabled')
    x, y, w, h = node['frame']
    words.append(f'[{x:g},{y:g} {w:g}x{h:g}]')
    lines.append('  ' * depth + ' '.join(words))
    for child in node.get('children', []):
        outline(child, depth + 1, lines, everything)
    return lines


def run(args, client):
    if args.command == 'status':
        return client.call('GET', '/status')
    if args.command == 'screenshot':
        query = f'?jpeg={args.jpeg}' if args.jpeg else ''
        data = client.call('GET', '/screenshot' + query)
        Path(args.output).write_bytes(data)
        return {'ok': True, 'path': args.output, 'bytes': len(data)}
    if args.command == 'tree':
        query = {k: v for k, v in (('app', args.app), ('depth', args.depth)) if v is not None}
        value = client.call('GET', '/tree' + ('?' + urllib.parse.urlencode(query) if query else ''))
        if args.json:
            return value
        print('\n'.join(outline(value['tree'], everything=args.all)))
        return None
    if args.command == 'tap':
        body = selector(args)
        if args.x is not None:
            body.update(x=args.x, y=args.y)
        if args.hold:
            body['hold'] = args.hold
        if args.double:
            body['double'] = True
        return client.call('POST', '/tap', body)
    if args.command == 'swipe':
        body = {'from': [args.x1, args.y1], 'to': [args.x2, args.y2], 'hold': args.hold}
        if args.velocity:
            body['velocity'] = args.velocity
        if args.app:
            body['app'] = args.app
        return client.call('POST', '/swipe', body)
    if args.command == 'type':
        body = dict(selector(args), text=args.text)
        if args.fast:
            body['fast'] = True
        # One character per XCTest call takes about half a second on a phone.
        return client.call('POST', '/type', body, timeout=120 + len(args.text))
    if args.command == 'press':
        return client.call('POST', '/press', {'button': args.button})
    if args.command == 'app':
        body = {'action': args.action}
        if args.bundle:
            body['bundle'] = args.bundle
        if args.arg:
            body['arguments'] = args.arg
        return client.call('POST', '/app', body)
    raise Failure(f'unknown command {args.command}')


def add_selector(parser):
    parser.add_argument('--label', help='exact accessibility label')
    parser.add_argument('--identifier', help='exact accessibility identifier')
    parser.add_argument('--contains', help='label substring')
    parser.add_argument('--type', help='element type, e.g. button, cell, textField')
    parser.add_argument('--index', type=int, help='which match, from 0')
    parser.add_argument('--timeout', type=float, help='seconds to wait for the element (default 5)')
    parser.add_argument('--app', help='bundle id, or springboard for system alerts')


def parser():
    root = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    root.add_argument('--device', help='UDID; optional when one runner is started')
    commands = root.add_subparsers(dest='command', required=True)
    start_command = commands.add_parser('start', help='run the runner and wait until it answers')
    start_command.add_argument('--products', help='Build/Products of build-for-testing')
    start_command.add_argument('--xctestrun', help='the .xctestrun file, instead of --products')
    start_command.add_argument('--app', default=DEFAULT_APP, help=f'bundle id to drive (default {DEFAULT_APP})')
    start_command.add_argument('--port', type=int, default=DEFAULT_PORT)
    start_command.add_argument('--wait', type=int, default=300, help='seconds to wait for the first answer')
    commands.add_parser('stop', help='end the runner')
    commands.add_parser('status', help='app state and screen size')
    shot = commands.add_parser('screenshot', help='save the whole screen')
    shot.add_argument('output')
    shot.add_argument('--jpeg', type=float, help='JPEG quality from 0.05 to 1, e.g. 0.7, instead of PNG')
    tree = commands.add_parser('tree', help='accessibility elements with frames in points')
    tree.add_argument('--app', help='bundle id, or springboard')
    tree.add_argument('--depth', type=int, help='levels of the full tree, unnamed containers included')
    tree.add_argument('--json', action='store_true')
    tree.add_argument('--all', action='store_true', help='also list unnamed containers')
    tap = commands.add_parser('tap', help='tap a point or an element')
    tap.add_argument('x', type=float, nargs='?')
    tap.add_argument('y', type=float, nargs='?')
    tap.add_argument('--hold', type=float, help='long press for this many seconds')
    tap.add_argument('--double', action='store_true')
    add_selector(tap)
    swipe = commands.add_parser('swipe', help='drag from one point to another')
    for name in ('x1', 'y1', 'x2', 'y2'):
        swipe.add_argument(name, type=float)
    swipe.add_argument('--hold', type=float, default=0.05, help='seconds to hold before moving')
    swipe.add_argument('--velocity', type=float, help='points per second')
    swipe.add_argument('--app')
    text = commands.add_parser('type', help='type into the focused field, or tap an element first')
    text.add_argument('text')
    text.add_argument('--fast', action='store_true',
                      help='send the text in one call; fields that work on every keystroke may drop characters')
    add_selector(text)
    press = commands.add_parser('press', help='press a hardware button')
    press.add_argument('button', choices=['home', 'volumeUp', 'volumeDown'])
    app = commands.add_parser('app', help='activate, launch, terminate or read the app state')
    app.add_argument('action', choices=['activate', 'launch', 'terminate', 'state'])
    app.add_argument('--bundle', help='bundle id (default: the one start was given)')
    app.add_argument('--arg', action='append', help='launch argument; repeatable')
    # Accept --device after the command as well (`start --device UDID`); SUPPRESS
    # keeps a value given before the command when it is not repeated after it.
    for command in commands.choices.values():
        command.add_argument('--device', default=argparse.SUPPRESS, help='UDID; optional when one runner is started')
    return root


def main(argv=None):
    args = parser().parse_args(argv)
    try:
        if args.command == 'start':
            if not args.device:
                raise Failure('start needs --device UDID (xcrun devicectl list devices, xcrun simctl list)')
            start(args)
        elif args.command == 'stop':
            stop(args)
        else:
            if args.command == 'tap' and (args.x is None) != (args.y is None):
                raise Failure('tap needs both x and y')
            if args.command == 'screenshot' and args.jpeg is not None and not 0.05 <= args.jpeg <= 1:
                raise Failure('--jpeg takes a quality from 0.05 to 1, e.g. 0.7')
            result = run(args, Client(load_state(args.device)))
            if result is not None:
                print(json.dumps(result, ensure_ascii=False))
    except (Failure, OSError, http.client.HTTPException) as error:
        print(f'error: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
