"""Offline PC effect-manager clocks for sword skills and combined attacks.

Use only with local matching game files. Run the private catalog export first.
Graphics work is excluded. Admission and phase gates, nested callbacks, manager
scans and group polling execute on the PC snapshot. See COMBAT_TECHNIQUES.md.
"""
from argparse import ArgumentParser
from collections import defaultdict, deque
import json
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE
from unicorn.x86_const import UC_X86_REG_ESP, UC_X86_REG_EAX, UC_X86_REG_ECX
from pal3_enemy_probe import Game, HOST, GROUP, VIEW

EMPTY=0x8E00000
CACHE=VIEW+0x4000
WORLD = 0x9000000
TRACK = WORLD + 0xF000
BASE = WORLD + 0x10000
# The secondary vtable (common track dispatch) precedes the primary by 12.
TABLE = dict(Action=0x56F5D8, Audio=0x56F668, Callback=0x56F710,
             Camera=0x56F768, Cylinder=0x56F7BC, Explosive=0x56F86C,
             Grid=0x56F8C0, Meteor=0x56F914, Model=0x56F96C, Particle=0x56F9D0,
             Quad=0x56FA24, Quake=0x56FA7C, Shock=0x56FAD0, Time=0x56FB28)

def fl(x):
    return struct.unpack("<f",struct.pack("<I",x))[0]

def bits(x):
    return struct.unpack("<I",struct.pack("<f",x))[0]

class Graph(Game):
    def __init__(self,game,snapshot,data,catalog):
        super().__init__(game,snapshot,data)
        self.catalog=[json.loads(row) for row in catalog.read_text(encoding="utf8").splitlines()]
        assert len(self.catalog)==560
        self.cpu.mem_map(WORLD,0x1010000)
        self.cpu.mem_map(EMPTY,0x10000)
        self.hits=[]
        self.cues=[]
        self.admissions=[]
        self.failed=False
        self.frame=0
        self.running=False
        self.links_by_id={int.from_bytes(self.links[i:i+4],"little"):self.links[i:i+60] for i in range(0,len(self.links),60)}
        for address,pop in [(0x50B330,0),(0x50AD30,32),(0x4CE460,4),(0x4CDC50,4),
                            (0x53E9C0,0),(0x53EA10,0),(0x4EF8B0,4)]:
            self.cpu.hook_add(UC_HOOK_CODE,self.skip,pop,begin=address,end=address)
        self.write(0x1895560,b"\x01"*16)
        self.cpu.hook_add(UC_HOOK_CODE,self.skip,4,begin=0x4D1BE0,end=0x4D1BE0)
        # Grid's renderer receives a clock and a final clear. Keep the
        # intervening 0x4c8bf0 phase loop and its per-track dispatch.
        for address in [0x4BC7E0,0x4BD7A0]:
            self.cpu.hook_add(UC_HOOK_CODE,self.skip,4,begin=address,end=address)
        self.cpu.mem_map(0x10027000,0x1000)
        for address,pop in [(0x10027090,0),(0x100274B0,12),(0x100270C0,0),(0x4BC8A0,0)]:
            self.cpu.hook_add(UC_HOOK_CODE,self.skip,pop,begin=address,end=address)
        self.next=0
        self.objects=defaultdict(deque)
        self.entries=[]
        self.received=[]
        self.phases=defaultdict(set)

    def skip(self,cpu,address,size,pop):
        handle=0
        if address==0x4CE340:
            sp=cpu.reg_read(UC_X86_REG_ESP)
            effect,group=self.word(sp+4),self.word(sp+20)
            if group:
                self.spawn(effect,group)
            else:
                assert cpu.reg_read(UC_X86_REG_ECX)==WORLD
                handle=len(self.admissions)+1
                self.admissions.append((self.frame,effect))
                if self.failed:
                    handle=0
                else:
                    self.spawn(effect,handle)
        if address==0x553082:
            sp=cpu.reg_read(UC_X86_REG_ESP)
            if self.word(sp+8)==0x5D4E54:
                self.cues.append((self.frame,self.word(sp+16)))
        if address==0x4EF8B0:
            self.hits.append(self.frame)
        super().skip(cpu,address,size,pop)
        if address==0x4CE340:
            cpu.reg_write(UC_X86_REG_EAX,handle)

    def build(self,kind,tracks,group):
        obj=BASE+0x2000*self.next
        self.next+=1
        assert self.next<=2048 and len(tracks)<=8
        self.write(obj,bytes(0x2000))
        table=TABLE[kind]
        assert self.word(table+4)==0x4C2850
        self.put(obj,table+12)
        self.put(obj+4,WORLD)
        self.put(obj+12,table)
        self.put(obj+0x18,obj+0x400)
        self.put(obj+0x28,8)
        self.put(obj+0x2c,4)
        if kind=="Callback":self.put(obj+0x3c,group)
        if kind=="Action":self.put(obj+0x30,-1)
        # A single texture frame and no vertices. These render-only
        # bookkeeping branches run after the phase list has been scanned.
        if kind=="Cylinder":self.write(obj+0x3f,b"\1")
        if kind=="Explosive":self.write(obj+0x43,b"\1")
        if kind=="Meteor":self.write(obj+0x47,b"\1")
        if kind=="Quad":self.put(obj+0x48,-1)
        for i in range(8):
            self.put(obj+0x400+0x98*i,obj+0xa00+i*0x200)
        for i,track in enumerate(tracks):
            self.write(TRACK,struct.pack("<31I",*track))
            queue=self.word(table+12+0x30)
            self.call(queue,TRACK,this=obj)
            phases=obj+0xa00+i*0x200
            routines=tuple(self.word(phases+0x48*j) for j in range(4))
            self.phases[kind].add(routines)
            # Keep the original scheduler, track starts, durations and repeat
            # control. Substitute only render callbacks with the game's own
            # duration gate. Child callbacks retain the actual 0x4c2f30 path.
            for j,routine in enumerate(routines):
                if routine==0x4D53E0 and self.running:
                    continue
                if routine not in (0,0x4CA400,0x4C1B00,0x4C2F30,0x4D2E10):
                    self.put(phases+0x48*j,0x4CA400)
        return obj

    def preload(self,effect,group,path=()):
        assert effect not in path
        entries=[]
        for kind,tracks,template in self.catalog[effect]:
            obj=self.build(kind,tracks,group)
            entries.append((kind,template,obj))
            if kind=="Callback":
                for track in tracks:
                    for col in (0,8,5,14):
                        child=int(round(fl(track[col])))
                        if child>0:self.preload(child,group,path+(effect,))
        self.objects[(effect,group)].append(entries)

    def spawn(self,effect,group):
        self.received.append((self.frame,effect))
        for kind,template,obj in self.objects[effect,group].popleft():
            i=next((i for i,(k,t,p) in enumerate(self.entries) if k==kind and t==template and self.word(p+8)&255),len(self.entries))
            if i==len(self.entries):self.entries.append((kind,template,obj))
            else:
                old=self.entries[i][2]
                self.put(obj+0x10,self.word(old+0x10))
                self.entries[i]=(kind,template,obj)
            self.write(WORLD+0x91c+20*i,struct.pack("<5I",list(TABLE).index(kind)+1,template,group,1,obj))

    def reset_world(self):
        self.write(WORLD,bytes(0x10000))
        self.put(WORLD,EMPTY+0xB000)
        self.next=0
        self.objects.clear()
        self.entries.clear()
        self.received.clear()
        self.cues.clear()

    def advance(self,time):
        self.call(0x4CDB70,bits(time),this=WORLD)
        # Grid's +8 changes on the subsequent draw scan. Model an empty
        # draw list at 4bc8a0. The group sees this on the next manager scan.
        for kind,_,obj in self.entries:
            if kind=="Grid" and not self.word(obj+0x24) and not self.word(obj+8)&255:
                self.call(0x4c8e10,this=obj)

    def active(self,group):
        return self.call(0x4CE580,group,this=WORLD)&255

    def trace(self,effect,hz):
        self.reset_world()
        self.frame=0
        self.preload(effect,1)
        self.spawn(effect,1)
        assert self.active(1)
        for f in range(1,hz*60):
            self.frame=f
            self.advance(f/hz)
            if not self.active(1):
                assert not any(self.objects.values())
                return f
        raise AssertionError((effect,"did not retire"))


    def cast(self,ident,hz,failed=False):
        self.reset_world()
        self.reset(706,5)
        self.running=True
        self.failed=failed
        self.hits.clear()
        self.admissions.clear()
        self.write(EMPTY,bytes(0x10000))
        sword=2201<=ident<=2224
        self.put(HOST+0x20,VIEW+0x3000)
        self.put(HOST+0x2c,EMPTY if sword else WORLD)
        self.put(HOST+0x30,WORLD if sword else EMPTY)
        self.put(WORLD+4,HOST)
        self.put(HOST+0x6c,bits(1))
        self.put(GROUP+0x4c,CACHE)
        self.put(CACHE+8,GROUP)
        self.write(CACHE+0x98c,self.links)
        self.put(GROUP+0xa0,0)
        self.put(GROUP+0xa4,0)
        self.put(GROUP+0xc8,3)
        self.write(GROUP+0xac0,struct.pack("<4I",0x10d if sword else 0x10e,ident,0,5))
        link=self.links_by_id[ident]
        for idx,offset in enumerate((4,32),1):
            effect=struct.unpack_from("<i",link,offset)[0]
            if effect>=0:self.preload(effect,idx)
        tick=struct.unpack("<II",struct.pack("<d",1/hz))
        changes=[]
        previous=bits(1)
        for frame in range(0,60*hz):
            self.frame=frame
            if frame:
                self.call(0x513060,*tick,this=HOST,end=0x5130a1)
            self.call(0x4fff60 if sword else 0x4ff5c0,0,this=GROUP)
            scale=self.word(HOST+0x6c)
            if scale!=previous:
                changes.append((frame,scale))
                previous=scale
            if self.word(GROUP+0xc8)==4:
                assert len(self.hits)==1,(ident,self.hits)
                self.running=False
                return dict(id=ident,hz=hz,failed=failed,start=list(self.admissions),
                    hit=self.hits[0],finish=frame,scales=changes,cues=list(self.cues),clock=self.word(HOST+0x50))
        raise AssertionError((ident,"callback stalled"))


def main():
    p=ArgumentParser(description=__doc__)
    p.add_argument("--graphs",action="store_true",help="neutral playback of both link stages except Bink")
    for name in ["game","snapshot","data","catalog","out"]:
        p.add_argument("--"+name, required=True, type=Path)
    a=p.parse_args()
    graph=Graph(a.game,a.snapshot,a.data,a.catalog)
    cases=[]
    if a.graphs:
        roots={struct.unpack_from("<i",link,offset)[0] for link in graph.links_by_id.values() for offset in (4,32)}-{-1}
        roots=sorted(r for r in roots if all(k!="Bink" for k,_,_ in graph.catalog[r]))
        for hz in (30,60):
            for index,root in enumerate(roots):
                if index%30==0:
                    print(hz,index,root,flush=True)
                try:
                    end=graph.trace(root,hz)
                except Exception:
                    print("Failed root",root,hz,flush=True)
                    raise
                cases.append(dict(root=root,hz=hz,end=end,events=list(graph.received),cues=list(graph.cues)))
        a.out.write_text(json.dumps(cases)+"\n",encoding="utf8")
        return
    for hz in (30,60):
        for ident in (*range(2201,2225),*range(501,511)):
            for fail in (False, True):
                cases.append(graph.cast(ident,hz,fail))
        print(f"{hz} Hz, {len(cases)} PC callbacks",flush=True)
    a.out.write_text(json.dumps(cases,indent=1)+"\n",encoding="utf8")

if __name__=="__main__":
    main()
