import subprocess, re, time, json, urllib.request, os, select
from pathlib import Path
from playwright.sync_api import sync_playwright, expect
root = Path(__file__).resolve().parents[1]
target = Path(os.environ.get("CARGO_TARGET_DIR", root / "rust/target")).resolve()
host_bin = target / "debug/examples/sim_host"
subprocess.run(["cargo", "build", "--locked", "--manifest-path", "rust/Cargo.toml", "--example", "sim_host"], cwd=root, check=True)
sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
def make_host(token, port=0):
    process = subprocess.Popen([str(host_bin), token, "3000", "2", str(port)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    if not select.select([process.stdout], [], [], 10)[0]:
        process.terminate()
        process.wait(timeout=5)
        raise RuntimeError("Host failed to become ready")
    match = re.search(r"port=(\d+)", process.stdout.readline())
    if match is None:
        process.terminate()
        process.wait(timeout=5)
        raise RuntimeError("Host did not report listening port")
    return process, int(match.group(1))

def stop_host(h):
    h.terminate()
    try:
        h.wait(timeout=5)
    except subprocess.TimeoutExpired:
        h.kill()
        h.wait()

h, port = make_host("ACCEPT12")
try:
    base=f'http://127.0.0.1:{port}/'
    def health():
        with urllib.request.urlopen(base+'health') as r: return json.load(r)['clients']
    with sync_playwright() as p:
        b=p.chromium.launch(executable_path=os.environ.get('CHROMIUM_BIN') or None,headless=True,args=['--no-sandbox','--disable-dev-shm-usage','--mute-audio'])
        errors=[]
        contexts=[b.new_context(viewport={'width':390,'height':844},is_mobile=True,has_touch=True) for _ in range(2)]
        pages=[ctx.new_page() for ctx in contexts]
        for page in pages:
            page.on('pageerror', lambda error:errors.append(str(error)))
            page.add_init_script("""window.__gains=[];const p=AudioContext.prototype;const orig=p.createGain;p.createGain=function(){const g=orig.call(this);window.__gains.push(g);return g;}""")
        a,c=pages
        a.goto(base+'?t=WRONG')
        a.locator('#joinBtn').click()
        expect(a.locator('#tokenBox')).to_be_visible(timeout=10000)
        a.locator('#tokenInput').fill('ACCEPT12')
        a.locator('#tokenApplyBtn').click()
        c.goto(base+'?t=ACCEPT12')
        c.locator('#joinBtn').click()
        for page in pages:
            expect(page.locator('#statusText')).to_have_text('Live Synced',timeout=10000)
            page.wait_for_function("Number(document.querySelector('#metricFrames').textContent.replaceAll(',','')) >= 20",timeout=10000)
            assert page.evaluate("document.documentElement.scrollWidth === document.documentElement.clientWidth")
        assert health()==2
        a.locator('#muteBtn').click()
        a.wait_for_function("window.__gains[0].gain.value < 0.01",timeout=5000)
        a.locator('#leaveBtn').click()
        expect(a.locator('#statusText')).to_have_text('Disconnected')
        deadline=time.time()+3
        while health()!=1 and time.time()<deadline: time.sleep(.05)
        assert health()==1
        a.locator('#joinBtn').click()
        expect(a.locator('#statusText')).to_have_text('Live Synced')
        a.wait_for_function("window.__gains[0].gain.value > 0.1",timeout=5000)
        a.wait_for_function("Number(document.querySelector('#metricFrames').textContent.replaceAll(',','')) >= 20",timeout=10000)
        assert health()==2
        last = [int(x.locator('#metricFrames').inner_text().replace(',', '')) for x in pages]
        stop_host(h)
        for page in pages:
            expect(page.locator('#statusText')).to_have_text('Connecting', timeout=5000)
        h, new_port = make_host("ACCEPT12", port)
        assert new_port == port
        for page, before in zip(pages, last):
            expect(page.locator('#statusText')).to_have_text('Live Synced', timeout=15000)
            page.wait_for_function("n => Number(document.querySelector('#metricFrames').textContent.replaceAll(',','')) >= n", arg=before+20, timeout=15000)
        assert health()==2
        stop_host(h)
        for page in pages:
            expect(page.locator('#statusText')).to_have_text('Connecting', timeout=5000)
        h, new_port = make_host("NEWROOM12", port)
        assert new_port == port
        for page in pages:
            expect(page.locator('#tokenBox')).to_be_visible(timeout=20000)
            page.locator('#tokenInput').fill('NEWROOM12')
            page.locator('#tokenApplyBtn').click()
        last = [int(x.locator('#metricFrames').inner_text().replace(',', '')) for x in pages]
        for page, before in zip(pages,last):
            expect(page.locator('#statusText')).to_have_text('Live Synced',timeout=15000)
            page.wait_for_function("n => Number(document.querySelector('#metricFrames').textContent.replaceAll(',','')) >= n",arg=before+20,timeout=15000)
        assert health()==2
        assert not errors,errors
        print(json.dumps({'sha':sha,'client_count':health(),'bad_token_recovery':True,'mute_leave_rejoin_gain':True,'host_restart_recovery':True,'rotated_token_recovery':True,'overflow':False,'page_errors':errors,'receivers':[{'frames':x.locator('#metricFrames').inner_text(),'metrics':x.locator('#metricFrameSub').inner_text(),'clock':x.locator('#metricClockSub').inner_text()} for x in pages]}))
        b.close()
finally:
    stop_host(h)
