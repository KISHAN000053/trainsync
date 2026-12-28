from PIL import Image,ImageDraw,ImageFont
from pathlib import Path
import numpy as np, math, subprocess, os
from functools import lru_cache
out=Path(__file__).resolve().parent
W,H=1920,1080; FPS=30; DUR=29
R=os.environ.get("FONT_REGULAR","/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")
B=os.environ.get("FONT_BOLD","/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf")
@lru_cache(maxsize=None)
def ft(n,b=False):return ImageFont.truetype(B if b else R,n)
white='#f1f5f9'; muted='#94a3b8'; cyan='#22d3ee'; green='#34d399'; dark='#0b0f17'; panel='#131a26'
yy,xx=np.mgrid[:H,:W]
glow=np.exp(-(((xx-1350)/850)**2+((yy-420)/650)**2))
bg=np.zeros((H,W,3),np.uint8)
for c,base,v in zip(range(3),(11,15,23),(5,19,27)): bg[:,:,c]=(base+v*glow).astype('uint8')
base=Image.fromarray(bg)
assets={}
for f in out.glob('*.png'):
 if f.stem.startswith(('waiting-','stream','tune','idle-')):
  assets[f.stem]=Image.open(f).convert('RGB').resize((366,844),Image.Resampling.LANCZOS)
def text(d,xy,s,n,color=white,bold=False): d.text(xy,s,font=ft(n,bold),fill=color)
def wrap(d,xy,s,n,width,color=muted,bold=False,gap=12):
 x,y=xy;line=''
 for word in s.split():
  p=(line+' '+word).strip()
  if line and d.textlength(p,font=ft(n,bold))>width:
   text(d,(x,y),line,n,color,bold); y+=n+gap;line=word
  else:line=p
 text(d,(x,y),line,n,color,bold)
 return y+n
def phone(im,x,y,w,h,asset,tag):
 d=ImageDraw.Draw(im)
 d.rounded_rectangle((x-9,y-9,x+w+9,y+h+9),radius=31,fill='#263949',outline='#3d5261',width=2)
 a=assets[asset]
 im.paste(a,(x,y))
 d.rounded_rectangle((x-9,y-9,x+w+9,y+h+9),radius=31,outline='#405568',width=2)
 text(d,(x+10,y+h+26),tag,23,muted,True)
def rounded(d,xy,fill=panel,r=22):d.rounded_rectangle(xy,radius=r,fill=fill,outline='#263748',width=2)
def chip(d,x,y,label,color=cyan):
 ww=int(d.textlength(label,font=ft(24,True)))+40
 rounded(d,(x,y,x+ww,y+45),fill='#102e3b',r=21);text(d,(x+20,y+8),label,24,color,True)
def draw(t):
 im=base.copy();d=ImageDraw.Draw(im)
 # subtle train-line identity
 d.line((96,1024,1824,1024),fill='#234250',width=2)
 k=t*0.48
 for n in range(24):
  xx=90+n*75
  d.ellipse((xx,1020,xx+8,1028),fill=cyan if n<=((t/DUR)*24) else '#263a46')
 text(d,(90,47),"TRAINSYNC",29,cyan,True)
 text(d,(1455,49),"OFFLINE AUDIO SHARING",22,muted,True)
 if t<3.5:
  chip(d,100,159,"ONE HOST / MANY LISTENERS")
  text(d,(95,247),"One movie.",104,white,True)
  text(d,(95,366),"Everyone hears.",80,cyan,True)
  wrap(d,(102,518),"Share permitted audio over a private phone hotspot. Friends listen in their own browsers.",36,850)
  # symbolic network graphic (not fabricated product UI)
  for a in [0,1]:
   px=1400+a*175;py=330+a*215
   d.line((1120,540,px,py+75),fill='#127886',width=6)
   rounded(d,(px-65,py,px+105,py+151),fill='#112939',r=30)
   text(d,(px-21,py+36),"♫",55,cyan,True)
  rounded(d,(995,430,1225,622),fill='#142938',r=32)
  d.polygon(((1060,470),(1060,579),(1160,524)),fill=cyan)
  text(d,(1010,656),"Host  •  Friends",25,muted)
  text(d,(103,863),"Open-source / Android host / Browser receivers",25,muted)
 elif t<9.5:
  chip(d,100,148,"01 / HOST PHONE")
  text(d,(95,224),"Start on Android.",76,white,True)
  instructions=[("1","Enable private Mobile Hotspot","Use a password-protected hotspot. Mobile data may stay off."),
  ("2","Open TrainSync","Share the hotspot link or QR."),
  ("3","Test, then share audio","Choose Test Tone, then Movie / App Audio or Local File.")]
  for i,(n,a,b) in enumerate(instructions):
   y=360+i*175
   rounded(d,(100,y,1808,y+141),fill='#131a26')
   d.ellipse((127,y+33,203,y+109),fill='#163d4a')
   text(d,(152,y+45),n,43,cyan,True)
   text(d,(240,y+17),a,43,white,True);text(d,(240,y+75),b,28,muted)
  text(d,(105,935),"Documented host instructions  •  Android host not captured in this demo",22,muted)
 elif t<15.5:
  chip(d,95,150,"02 / BROWSER RECEIVERS")
  text(d,(92,226),"Tap to join.",82,white,True)
  wrap(d,(100,349),"Friends connect to the hotspot, open the link and tap Join Audio.",36,760)
  wrap(d,(100,535),"No receiver app installation.",32,720,cyan,True)
  wrap(d,(100,654),"Wait for Live Synced: clock estimate + scheduled PCM. Actual browser screens.",30,750,muted)
  name='waiting' if t<10.7 else f"stream{min(3,int((t-10.7)/1.1))}"
  phone(im,930,104,366,844,name+'-1','RECEIVER A')
  phone(im,1400,104,366,844,name+'-2','RECEIVER B')
  if t<10.7:
   d=ImageDraw.Draw(im)
   for x in [930,1400]:
    d.rounded_rectangle((x+16,184,x+350,252),radius=15,outline=cyan,width=4)
 elif t<21.5:
  chip(d,95,150,"03 / TUNE EACH RECEIVER")
  text(d,(95,223),"Adjust your sync.",68,white,True)
  wrap(d,(100,360),"Offset: compensate for different earbud delays.",35,760)
  wrap(d,(100,534),"Train Safe: larger jitter buffer.",35,760)
  text(d,(100,754),"Independent control on each browser.",29,cyan,True)
  name=f"tune{min(3,int((t-15.5)/1.4))}"
  phone(im,930,104,366,844,name+'-1','RECEIVER A  •  -50 ms')
  phone(im,1400,104,366,844,name+'-2','RECEIVER B  •  TRAIN SAFE')
  d=ImageDraw.Draw(im)
  d.rounded_rectangle((945,495,1282,675),radius=15,outline=cyan,width=3)
  d.rounded_rectangle((1415,810,1752,920),radius=15,outline=cyan,width=3)
  text(d,(100,922),"Clock estimate does not measure earbud delay.",22,muted)
 elif t<25.5:
  chip(d,95,150,"04 / HOST IDLE")
  text(d,(95,220),"Waiting for audio.",68,white,True)
  wrap(d,(100,355),"When the synthetic stream ends, the host is still reachable.",35,760)
  wrap(d,(100,570),"The receiver no longer claims Live Synced until new PCM is scheduled.",31,740,cyan,True)
  text(d,(100,920),"Actual idle-state capture • no hardware latency claim",22,muted)
  phone(im,930,104,366,844,'idle-1','RECEIVER A')
  phone(im,1400,104,366,844,'idle-2','RECEIVER B')
 else:
  chip(d,100,173,"READY TO TRY?")
  text(d,(95,250),"TrainSync",132,white,True)
  text(d,(105,410),"Movie nights. Share the sound.",54,cyan,True)
  wrap(d,(105,535),"Android host + browser receivers. Use permitted audio; some apps block capture.",36,1140)
  rounded(d,(103,740,1810,866),fill='#142939')
  text(d,(137,773),"github.com/KISHAN000053/trainsync",43,white,True)
  text(d,(106,928),"Demo: actual Rust loopback host + two browser receivers. Physical earbuds not tested.",25,muted)
 # animate modest entrance via fade to dark, no crossfades between text layouts
 seg=min(t%1e9,4)
 boundaries=[3.5,9.5,15.5,21.5,25.5]
 delta=min([abs(t-b) for b in boundaries]+[999])
 if delta<.16:im=Image.blend(Image.new('RGB',(W,H),dark),im,max(.1,delta/.16))
 return im
for t in [0.5,5.5,10.0,12.5,16.5,20.5,23.0,27.0,3.47,9.53]:
 draw(t).resize((960,540)).save(out/f"preview-{t:.2f}.jpg",quality=90)
draw(.5).save(out.parent/'brag.jpg',quality=94)
import sys
if "--preview" in sys.argv: sys.exit(0)
cmd=['ffmpeg','-y','-v','error','-f','rawvideo','-pixel_format','rgb24','-video_size',f'{W}x{H}','-framerate',str(FPS),'-i','-','-an','-c:v','libx264','-preset','fast','-crf','20','-pix_fmt','yuv420p','-movflags','+faststart',str(out.parent/'TrainSync-demo.mp4')]
p=subprocess.Popen(cmd,stdin=subprocess.PIPE)
for i in range(FPS*DUR):
 p.stdin.write(draw(.5 if i==0 else i/FPS).tobytes())
p.stdin.close();assert p.wait()==0
