"""Measure server behavior independently of KeePassZ. stdout is a list of test skips."""
import base64
import http.client
import os
import sys
import time
import urllib.parse

url = urllib.parse.urlsplit(os.environ['DAV_URL'])
if url.hostname != '127.0.0.1':
    raise SystemExit('Expected loopback test server')
creds = (os.environ['DAV_USER'] + ':' + os.environ['DAV_PASSWORD']).encode()
auth = 'Basic ' + base64.b64encode(creds).decode()


def request(method, data=None, **headers):
    conn = http.client.HTTPConnection(url.hostname, url.port, timeout=5)
    try:
        conn.request(method, url.path + '/probe.kdbx', data, {'Authorization': auth, **headers})
        response = conn.getresponse()
        return response.status, response.getheader('ETag', ''), response.read()
    finally:
        conn.close()


def put(data, **headers):
    status = request('PUT', data, **headers)[0]
    if status not in (200, 201, 204, 412):
        raise SystemExit(f'Unexpected probe PUT status: {status}')
    return status != 412


def report(name, supported, *tests):
    print(f'{name}: {"YES" if supported else "NO"}', file=sys.stderr)
    if not supported:
        for test in tests:
            print(test)


for _ in range(90):
    try:
        if request('HEAD')[0] == 404:
            break
    except (OSError, http.client.HTTPException):
        pass
    time.sleep(1)
else:
    raise SystemExit('WebDAV server did not become ready')

if not put(b'first'):
    raise SystemExit('Initial probe PUT failed')
first = request('HEAD')[1]
put(b'second')
second = request('HEAD')[1]
report('ETag changed on rapid overwrite', bool(first and second and first != second))
create = not put(b'collision', **{'If-None-Match': '*'}) and request('GET')[2] == b'second'
report('If-None-Match: *', create, 'concurrent_creation')
time.sleep(2.1)
tag = request('HEAD')[1]
strong = tag.startswith('"') and tag.endswith('"')
report('Strong ETag after settling', strong)
current = strong and put(b'third', **{'If-Match': tag})
report('Current If-Match accepted', current)
stale = current and not put(b'stale', **{'If-Match': tag}) and request('GET')[2] == b'third'
report('Stale If-Match rejected', stale, 'concurrent_edit_during_merge')
