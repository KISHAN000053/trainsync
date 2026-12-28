import subprocess, re, time, json, urllib.request, os, select
from pathlib import Path
from playwright.sync_api import sync_playwright, expect
root = Path(__file__).resolve().parents[1]
target = Path(os.environ.get("CARGO_TARGET_DIR", root / "rust/target")).resolve()
host_bin = target / "debug/examples/sim_host"
subprocess.run(["cargo", "build", "--locked", "--manifest-path", "rust/Cargo.toml", "--example", "sim_host"], cwd=root, check=True)
sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
h = subprocess.Popen([str(host_bin), "ACCEPT12", "3000", "2"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
try:
    if not select.select([h.stdout], [], [], 10)[0]:
        raise RuntimeError('Host failed to become ready')
    port=int(re.search(r'port=(\d+)',h.stdout.readline()).group(1))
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
        assert not errors,errors
        print(json.dumps({'sha':sha,'client_count':health(),'bad_token_recovery':True,'mute_leave_rejoin_gain':True,'overflow':False,'page_errors':errors,'receivers':[{'frames':x.locator('#metricFrames').inner_text(),'metrics':x.locator('#metricFrameSub').inner_text(),'clock':x.locator('#metricClockSub').inner_text()} for x in pages]}))
        b.close()
finally:
    h.terminate()
    try: h.wait(timeout=5)
    except subprocess.TimeoutExpired:
        h.kill()
        h.wait()
