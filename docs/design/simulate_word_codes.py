# 模擬兩套構詞碼規則的碰撞率與單字被擠情形。
# 用法：python simulate_word_codes.py cangjie5.base.dict.yaml phrase.occ 50000 中文,電腦
#   cangjie5.base.dict.yaml 來自 https://github.com/rime/rime-cangjie
#   phrase.occ 來自 https://github.com/openvanilla/McBopomofo (Source/Data)
# 參數：碼表、詞頻檔、取前 N 個高頻詞、要印出的範例詞（逗號分隔）
import sys, collections, re
base, occ = sys.argv[1], sys.argv[2]
codes = {}
started=False
for line in open(base, encoding='utf-8'):
    if line.startswith('...'): started=True; continue
    if not started or line.startswith('#'): continue
    p=line.rstrip('\n').split('\t')
    if len(p)<2 or not re.fullmatch('[a-y]+',p[1]) or p[1][0] in 'xz': continue
    c=p[0]
    if len(c)!=1: continue
    if c not in codes or len(p[1])>len(codes[c]): codes[c]=p[1]
freq={}
for line in open(occ, encoding='utf-8'):
    p=line.split()
    if len(p)==2 and p[1].isdigit(): freq[p[0]]=int(p[1])
def f(c, k):  # a first, b second, z last
    if k=='a': return c[0]
    if k=='z': return c[-1]
    if k=='b': return c[1] if len(c)>2 else ''
R4={2:'AaAzBaBz',3:'AaBaCaCz',4:'AaBaCaZz'}
R5={2:'AaAzBaBbBz',3:'AaAzBaBzCz',4:'AaBaCaYzZz'}
def enc(w, rules):
    n=len(w); r=rules[min(n,4)]; out=''
    for i in range(0,len(r),2):
        ch=r[i]; k=r[i+1]
        idx={'A':0,'B':1,'C':2,'Y':n-2,'Z':n-1}[ch]
        out+=f(codes[w[idx]],k)
    return out
words=[w for w in freq if 2<=len(w)<=6 and all(ch in codes for ch in w) and freq[w]>0]
words.sort(key=lambda w:-freq[w])
top=words[:int(sys.argv[3])]
chars=[c for c in codes]
for name,rules in (('首尾四碼',R4),('RIME五碼',R5)):
    idx=collections.defaultdict(list)
    for c in chars: idx[codes[c]].append((freq.get(c,0),c))
    for w in top: idx[enc(w,rules)].append((freq[w],w))
    first=0; top5=0; tot=0
    for w in top:
        lst=sorted(idx[enc(w,rules)],reverse=True); r=[x[1] for x in lst].index(w)
        tot+=freq[w]; first+=freq[w]*(r==0); top5+=freq[w]*(r<5)
    print(name, '詞頻加權：首選命中 %.1f%%，前5命中 %.1f%%' % (100*first/tot,100*top5/tot))
    for w in sys.argv[4].split(','):
        c=enc(w,rules); lst=sorted(idx[c],reverse=True)[:6]
        print('  ',w,c,' '.join('%s(%d)'%(x[1],x[0]) for x in lst))
for c in '中文電腦倉頡輸入法今天氣我們學生台灣': print(c,codes.get(c),freq.get(c),end='; ')
print()
for name,rules in (('首尾四碼',R4),('RIME五碼',R5)):
    idx=collections.defaultdict(list)
    for c in chars: idx[codes[c]].append((freq.get(c,0),c))
    for w in top: idx[enc(w,rules)].append((freq[w],w))
    tot=0; bad=0; ex=[]
    for c in chars:
        fc=freq.get(c,0); tot+=fc
        lst=sorted(idx[codes[c]],reverse=True)
        top1=lst[0][1]
        if len(top1)>1 and fc>0:
            # displaced by a word
            if [x[1] for x in lst].index(c) > [x[1] for x in lst if len(x[1])==1].index(c):
                bad+=fc; ex.append((fc,c,codes[c],top1))
    ex.sort(reverse=True)
    print(name,'單字被詞擠下原本名次（字頻加權）%.2f%%'%(100*bad/tot), ex[:8])
