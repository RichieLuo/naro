#!/usr/bin/env python3
"""Install a verified Naro bundle; restart only after all hosted tasks become idle.

Usage: python3 -I desktop/scripts/install-macos.py STAGING_DIRECTORY
Staging must contain Naro.app, web.sha256 and version. Saved account state restores remote access.
"""
from hashlib import sha256
import hmac
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError
from urllib.request import ProxyHandler, Request, build_opener

# Pairing and local host checks must never leak through a configured HTTP proxy.
urlopen = build_opener(ProxyHandler({})).open

STAGE = Path(sys.argv[1]).resolve()
APP = Path('/Applications/Naro.app')
SOURCE = STAGE / 'Naro.app'
STATE = Path.home() / 'Library/Application Support/narolink'
LOCAL = 'http://127.0.0.1:4318'
PUBLIC = 'https://relay.naro.chat'
VERSION = (STAGE / 'version').read_text().strip()
STATUS = STAGE / 'installation-status.json'
BINARY = Path('Contents/MacOS/narolink')


def report(phase, **extra):
    data = {'phase': phase, 'version': VERSION, 'time': time.strftime('%Y-%m-%dT%H:%M:%S%z'), **extra}
    temp = STATUS.with_suffix('.tmp')
    temp.write_text(json.dumps(data, ensure_ascii=False, indent=2) + '\n')
    os.replace(temp, STATUS)
    print(json.dumps(data, ensure_ascii=False), flush=True)


def request(origin, route, cookie='', body=None):
    headers = {'Cookie': cookie} if cookie else {}
    if body is not None:
        headers.update({'Origin': origin, 'Content-Type': 'application/json'})
    with urlopen(Request(origin + route, headers=headers, data=json.dumps(body).encode() if body is not None else None), timeout=12) as response:
        data = response.read()
        return (json.loads(data) if data else None), response.headers.get('Set-Cookie')


def pair():
    key = (STATE / 'pairing.key').read_bytes()
    tag = hmac.digest(key, f'pair:{int(time.time()) // 300}'.encode(), 'sha256')
    code = str(int.from_bytes(tag[:8], 'big') % 100000000).zfill(8)
    return request(LOCAL, '/api/pair', body={'code': code})[1].split(';')[0]


def verify_assets(origin):
    for line in (STAGE / 'web.sha256').read_text().splitlines():
        digest, asset = line.split(maxsplit=1)
        # OAuth callback CSS is served by the relay, not the desktop Gateway.
        if origin == LOCAL and asset == 'auth-result.css':
            continue
        route = '' if asset == 'index.html' else asset
        with urlopen(origin + '/' + route, timeout=15) as response:
            assert sha256(response.read()).hexdigest() == digest, 'Asset mismatch: ' + asset


def verify_helper_routes(cookie):
    runs, _ = request(LOCAL, '/api/orchestration/runs', cookie)
    assert isinstance(runs, list), 'Orchestration runs route missing'
    settings, _ = request(LOCAL, '/api/orchestration/settings', cookie)
    assert isinstance(settings, dict) and 'settings' in settings, 'Orchestration settings route missing'
    for route in ('/api/collaborations', '/api/teams', '/api/team-templates', '/api/team-capabilities'):
        try:
            request(LOCAL, route, cookie)
        except HTTPError as error:
            assert error.code == 404, 'Unexpected removed-route status: ' + route
        else:
            raise AssertionError('Obsolete team compatibility route remains: ' + route)


def verify_binary():
    assert sha256((APP / BINARY).read_bytes()).digest() == sha256((SOURCE / BINARY).read_bytes()).digest()
    subprocess.run(['/usr/bin/codesign', '--verify', '--deep', '--strict', APP], check=True)


def restart():
    key_digest = sha256((STATE / 'pairing.key').read_bytes()).digest()
    account_file = STATE / 'remote-account.json'
    account_digest = sha256(account_file.read_bytes()).digest() if account_file.exists() else None
    cookie = pair()
    stable = None
    report('installed_waiting_for_idle')
    while True:
        try:
            running, _ = request(LOCAL, '/api/runs', cookie)
            # The installed host may have active workers under either the old or new route.
            terminal = {'completed', 'failed', 'stopped', 'circuit_broken', 'needs_reconcile', 'stop_unconfirmed'}
            for route, key in (('/api/orchestration/runs', 'dispatches'), ('/api/collaborations', 'helpers')):
                try:
                    records, _ = request(LOCAL, route, cookie)
                except HTTPError as error:
                    if error.code != 404:
                        raise
                    records = []
                running = running or any(item.get('status') not in terminal
                                         for record in records for item in record.get(key, []))
            if running:
                stable = None
            elif stable is None:
                stable = time.monotonic()
            elif time.monotonic() - stable >= 8 and not request(LOCAL, '/api/runs', cookie)[0]:
                break
        except Exception:
            stable = None
            cookie = pair()
        time.sleep(2)
    verify_binary()
    report('restarting_after_idle')
    subprocess.run(['/usr/bin/osascript', '-e', 'tell application id "chat.bato.narolink" to quit'], check=True, timeout=20)
    for _ in range(80):
        if subprocess.run(['/usr/bin/pgrep', '-f', '^/Applications/Naro\\.app/Contents/MacOS/narolink$'], capture_output=True).returncode:
            break
        time.sleep(.25)
    else:
        raise RuntimeError('Naro did not quit normally; no forced termination attempted')
    # Account-based hosts restore the saved account directly; do not inject the
    # retired shared-token environment from older installation helpers.
    subprocess.run(['/usr/bin/open', '-a', str(APP)], check=True, timeout=30)
    last = None
    for _ in range(60):
        try:
            verify_binary()
            verify_assets(LOCAL)
            cookie = pair()
            assert request(LOCAL, '/api/access', cookie)[0]['paired']
            verify_helper_routes(cookie)
            if account_digest is not None:
                assert sha256(account_file.read_bytes()).digest() == account_digest, 'Saved account changed'
            key = (STATE / 'pairing.key').read_bytes()
            assert sha256(key).digest() == key_digest
            device = sha256(hmac.digest(key, b'relay-device-key:v1', 'sha256')).hexdigest()[:32]
            remote, _ = request(LOCAL, '/api/local/remote/status', cookie)
            assert remote.get('connected') is True, 'Desktop relay connection has not recovered'
            assert remote.get('device_id') == device, 'Relay device identity changed'
            assert remote.get('url') == PUBLIC, 'Desktop restored a different relay'
            # Remote /api/access now requires an account session. Verify the local
            # authenticated WSS status instead of making an anonymous request.
            report('restarted_verified', pairing_preserved=True, local_assets_match=True,
                   desktop_reports_relay_connected=True, remote_device_id=device)
            return
        except Exception as error:
            last = str(error)
            time.sleep(2)
    raise RuntimeError('Post-restart verification failed: ' + str(last))


def install():
    assert APP.is_dir() and SOURCE.is_dir()
    assert all(c.isalnum() or c in '._-' for c in VERSION)
    if os.environ.get('NARO_SKIP_PUBLIC_ASSETS') != '1':
        verify_assets(PUBLIC)
    subprocess.run(['/usr/bin/codesign', '--verify', '--deep', '--strict', SOURCE], check=True)
    staging = Path(tempfile.mkdtemp(prefix='.naro-install-', dir=APP.parent))
    staged = staging / APP.name
    try:
        subprocess.run(['/usr/bin/ditto', SOURCE, staged], check=True)
        shutil.rmtree(APP)
        os.rename(staged, APP)
        verify_binary()
        report('installed_on_disk')
    finally:
        shutil.rmtree(staging, ignore_errors=True)
    # launchd cannot read a removable-volume workspace under macOS privacy rules.
    # Stage the already-inspected updater outside that volume before scheduling.
    updater = STAGE / 'install-macos.py'
    if Path(__file__).resolve() != updater:
        updater.write_bytes(Path(__file__).read_bytes())
    label = 'chat.bato.narolink.upgrade.' + VERSION
    plist = STAGE / 'restart-once.plist'
    plist.write_bytes(plistlib.dumps({'Label': label, 'ProgramArguments': ['/usr/bin/python3', '-I', str(updater), str(STAGE), 'restart'], 'RunAtLoad': True, 'KeepAlive': False, 'StandardOutPath': str(STAGE / 'restart.log'), 'StandardErrorPath': str(STAGE / 'restart-error.log')}))
    subprocess.run(['/bin/launchctl', 'bootstrap', 'gui/' + str(os.getuid()), plist], check=True)
    report('installed_restart_scheduled')


try:
    restart() if len(sys.argv) > 2 and sys.argv[2] == 'restart' else install()
except Exception as error:
    report('failed', error=str(error))
    raise
