import struct,json,subprocess,os,random,csv
def rd(p):
    b=open(p,'rb').read();i=12;f=None
    while i+8<=len(b):
        k=b[i:i+4];s=struct.unpack('<I',b[i+4:i+8])[0];d=b[i+8:i+8+s]
        if k==b'fmt ':f=struct.unpack('<HHIIHH',d[:16])
        if k==b'data':
            assert f[1]==1 and f[2]==16000,(p,f)
            return list(struct.unpack(f'<{len(d)//2}h',d)) if f[5]==16 else [max(-32768,min(32767,round(x*32767))) for x in struct.unpack(f'<{len(d)//4}f',d[:len(d)//4*4])]
        i+=8+s+(s&1)
def wr(p,a):
    d=struct.pack(f'<{len(a)}h',*a);open(p,'wb').write(b'RIFF'+struct.pack('<I',36+len(d))+b'WAVEfmt '+struct.pack('<IHHIIHH',16,1,1,16000,32000,2,16)+b'data'+struct.pack('<I',len(d))+d)
def tsv(p,w):
    return [r for r in (l.rstrip('\n').split('\t') for l in open(p)) if os.path.exists(w+'/'+r[1])]

random.seed(7);el=tsv('fl/test.tsv','fl/wav');en=tsv('fe/dev.tsv','fe/wav');random.shuffle(el);random.shuffle(en)
seen={r[2] for r in el[:140]};el=[r for r in el[140:] if r[2] not in seen];seen={r[2] for r in en[:40]};en=[r for r in en[40:] if r[2] not in seen]
random.seed(99);M=[];E=iter(el);N=iter(en)
def trim(a):
    i=next((k for k,x in enumerate(a) if abs(x)>300),0);j=len(a)-next((k for k,x in enumerate(reversed(a)) if abs(x)>300),0);return a[max(0,i-800):j+800]
def g(a,db):f=10**(db/20);return [max(-32768,min(32767,round(x*f))) for x in a]
def add(s,n,a,ref):
    p=f'{os.getcwd()}/h/{s}-{n:03}.wav';wr(p,a);M.append(dict(set=s,file=p,ref=ref,sec=len(a)/16000))
G=lambda:(lambda r:(trim(rd('fl/wav/'+r[1])),r[2]))(next(E));A=lambda:(lambda r:(trim(rd('fe/wav/'+r[1])),r[2]))(next(N))
noise=lambda n:[round(random.gauss(0,60)) for _ in range(n)]
for n in range(60):x,t=G();add('el',n,x,t)
for n in range(30):x,t=A();add('en',n,x,t)
for n in range(24):(x,t),(y,u)=A(),G();add('en-el',n,x+noise(6000)+y,t+' '+u)
for n in range(24):(x,t),(y,u)=G(),A();add('nogap',n,x+y,t+' '+u)
for n in range(24):(x,t),(y,u)=G(),A();d=12 if n%2 else -12;add('level',n,x+noise(5000)+g(y,d),t+' '+u)
for n in range(12):
    q=[G(),A(),G(),A()];a=[];
    for x,t in q:a+=x+noise(5000)
    if len(a)<34*16000:add('many',n,a,' '.join(t for _,t in q))
for n,l in enumerate(open('terms2.txt')):
    subprocess.run(['say','-v','Melina','-o','h/t.wav','--data-format=LEI16@16000',l.strip()],check=True);add('terms',n,rd('h/t.wav'),l.strip())
json.dump(M,open('man2.json','w'),ensure_ascii=False);open('list2.txt','w').write('\n'.join(m['file'] for m in M)+'\n');print(len(M),sum(m['sec'] for m in M))
