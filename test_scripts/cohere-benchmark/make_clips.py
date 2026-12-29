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
random.seed(7);el=tsv('fl/test.tsv','fl/wav');en=tsv('fe/dev.tsv','fe/wav');random.shuffle(el);random.shuffle(en);M=[]
def add(s,n,a,ref):
    p=f'{os.getcwd()}/c/{s}-{n:03}.wav';wr(p,a);M.append(dict(set=s,file=p,ref=ref,sec=len(a)/16000))
for n,r in enumerate(el[:100]): add('greek',n,rd('fl/wav/'+r[1]),r[2])
for n in range(40):
    a,b=el[100+n],en[n];add('switch',n,rd('fl/wav/'+a[1])+[0]*4800+rd('fe/wav/'+b[1]),a[2]+' '+b[2])
for n,l in enumerate(open('mixed.txt')):
    subprocess.run(['say','-v','Melina','-o','c/t.wav','--data-format=LEI16@16000',l.strip()],check=True);add('terms',n,rd('c/t.wav'),l.strip())
json.dump(M,open('man.json','w'),ensure_ascii=False);open('list.txt','w').write('\n'.join(m['file'] for m in M)+'\n')
for s in('greek','switch','terms'):print(s,sum(m['sec'] for m in M if m['set']==s))
