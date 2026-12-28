from pathlib import Path
import subprocess, re, json, time, os
from playwright.sync_api import sync_playwright
out=Path(__file__).parent
host=subprocess.Popen(["rust/target/debug/examples/sim_host","DEMO01","1800","2"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
line=host.stdout.readline()
m=re.search(r"port=(\d+)",line)
assert m,repr(line)
url=f"http://127.0.0.1:{m.group(1)}/?t=DEMO01"
report={"fixture":"actual Rust sim_host, generated PCM, two Chromium mobile viewports on loopback","host_ready":True,"events":[]}
try:
 with sync_playwright() as pw:
  browser=pw.chromium.launch(executable_path=os.environ.get("CHROMIUM_BIN"),headless=True,args=["--no-sandbox","--autoplay-policy=no-user-gesture-required","--disable-dev-shm-usage"])
  ps=[]
  errors=[]
  for i in range(2):
   ctx=browser.new_context(viewport={"width":390,"height":900},device_scale_factor=2,is_mobile=True,has_touch=True,locale="en-US")
   p=ctx.new_page()
   p.on("pageerror",lambda e: errors.append(str(e)))
   p.goto(url,wait_until="load");p.locator("#joinBtn").wait_for()
   ps.append(p)
  def snaps(name):
   for i,p in enumerate(ps):
    p.screenshot(path=str(out/f"{name}-{i+1}.png"),animations="disabled")
   report["events"].append({"name":name,"receivers":[{"status":p.locator("#statusText").inner_text(),"frames":p.locator("#metricFrames").inner_text(),"format":p.locator("#metricFormat").inner_text(),"lip":p.locator("#lipSyncValue").inner_text(),"buffer":p.locator("#bufferTargetReadout").inner_text(),"frame_sub":p.locator("#metricFrameSub").inner_text(),"clock":p.locator("#metricClockSub").inner_text(),"scrollWidth":p.evaluate("document.documentElement.scrollWidth"),"clientWidth":p.evaluate("document.documentElement.clientWidth")} for p in ps]})
  snaps("waiting")
  ps[0].locator("#joinBtn").tap()
  ps[1].locator("#joinBtn").tap()
  for p in ps:
   p.wait_for_function("Number(document.getElementById('metricFrames').textContent.replace(/,/g,''))>20",timeout=10000)
  for n in range(4):
   snaps(f"stream{n}")
   time.sleep(.40)
  ps[0].locator("#nudgeMinusBtn").tap()
  ps[1].locator("[data-mode-ms='180']").tap()
  for n in range(4):
   snaps(f"tune{n}")
   time.sleep(.4)
  assert not errors,errors
  assert ps[0].locator("#lipSyncValue").inner_text()=="-50 ms"
  assert ps[1].locator("#bufferTargetReadout").inner_text()=="180 ms"
  report["browser_errors"]=errors
  report["verified"]=True
  browser.close()
finally:
 host.terminate()
 try:host.wait(2)
 except:host.kill()
(out/"capture.json").write_text(json.dumps(report,indent=2))
print(json.dumps(report,indent=2))
