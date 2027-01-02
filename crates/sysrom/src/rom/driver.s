* Driver for the two decoders of the Digital Video cartridge (calls and events: Green Book, May 1994, IX.8; registers: OpenCDI src/dvc.rs).
* IMPEG is 1 for the 490's cartridge. Register use throughout: a2 static storage, a3 record of one half, a1 path, a5 caller's registers.

FMV       equ $E04000
V_SIZE    equ FMV+$02
V_PRPA    equ FMV+$06
V_TCSP    equ FMV+$58
V_TCHM    equ FMV+$5A
V_PICI    equ FMV+$5C
V_IER     equ FMV+$60
V_ISR     equ FMV+$62
V_TIMER   equ FMV+$64
V_BORDER  equ FMV+$66
V_WINDOW  equ FMV+$74
V_CMD     equ FMV+$C0
V_VIDCMD  equ FMV+$C2
V_STREAM  equ FMV+$C4
V_IVEC    equ FMV+$DC
FMA       equ $E03000+IMPEG*$1200
A_CMD     equ FMA+$00
A_STREAM  equ FMA+$08
A_ATT     equ FMA+$0C
A_IVEC    equ FMA+$0C
A_CLOCK   equ FMA+$10
A_HEAD    equ FMA+$14
A_ISR     equ FMA+$1A
A_IER     equ FMA+$1C
A_INDEX   equ FMA+$22
A_DATA    equ FMA+$24
DMA1      equ $80004040
* first status register of the MCD212: bit 5 changes at each field end
DISPLAY   equ $4FFFF1
SYNCS     equ 200

VEC_V     equ $5A
VEC_A     equ $7B
C_PLAY    equ $08
C_PAUSE   equ $10
C_CONT    equ $20
C_STOP    equ $80
C_DECODE  equ $1000
C_DMA     equ $8000
A_STOP    equ 1
A_ARM     equ 2
* a timer interrupt each 10 ms during a play
TICKS     equ 55
PACKWORK  equ 232+IMPEG*26
PACKREST  equ 185+IMPEG*17
* the same for a sound pack
SNDWORK   equ 48
SNDREST   equ 52
IDLEWORK  equ 17
* a timer turn with pictures alone, and with sound too
TURNWORK  equ 143-IMPEG*40
TURNBOTH  equ 265-IMPEG*8
* a pack of a play from memory
MEMSOUND  equ 68
MEMPACK   equ 446+IMPEG*13
SINGLE    equ $7FFFFFFF
SECV      equ 2324
SECA      equ 2304
* 22.5 kHz: how long before its clock reference a sector goes, how long before its time the first picture may start
LEAD      equ 600-IMPEG*180
STARTONE  equ 440-IMPEG*140
STARTSYNC equ 530-IMPEG*230
* the same for a film of another rate than 25 pictures a second
STARTFAST equ 315
APART     equ 900

* status and trigger bits (figures IX.8.10 and IX.8.19)
EV_PIC    equ 2
EV_GOP    equ 4
EV_SOS    equ 8
EV_LPD    equ $10
EV_CNP    equ $20
EV_EOI    equ $40
EV_EOS    equ $80
EV_BUF    equ $100
EV_NIS    equ $200
FAILED    equ $8001
MUTED     equ $80FF80FF

* map descriptors (figures IX.8.6, IX.8.15 and IX.8.26)
MD_NEXT   equ 0
MD_FREE   equ 4
MD_FREEID equ 8
MD_ALLOC  equ 12
MD_PATHS  equ 16
MD_HEAD   equ 112
MD_TYPE   equ 2
MD_STREAM equ 4
MD_STLOOP equ 6
MD_ENLOOP equ 10
MD_LPCNT  equ 14
MD_LCNTR  equ 16
MD_IMGSZ  equ 18
MD_ATT    equ 18
MD_DECWIN equ 22
MD_DECOFF equ 26
MD_SCRORG equ 30
MD_SCROFF equ 34
MD_BCOL   equ 38
MD_SPEED  equ 42
MD_TIMECD equ 46
MD_TMPREF equ 50
MD_PICRT  equ 52

* record of one half
H_AUD     equ 0
H_PLAY    equ 2
H_PAUS    equ 3
H_FRZ     equ 4
H_SHOWN   equ 5
H_ON      equ 6
H_START   equ 7
H_CLKON   equ 8
H_HAVEPT  equ 9
H_DRAIN   equ 10
* 11 of the first record is S_MADE, of the second S_HELD
* the map descriptor table, in memory of its own while the device is in use
H_TAB     equ 12
H_OTHER   equ 16
H_OWN     equ 20
H_LAST    equ 24
H_STAT    equ 26
H_PD      equ 28
H_PID     equ 32
H_MAP     equ 34
H_DATA    equ 36
H_SIZE    equ 40
H_SPEED   equ 44
H_ASY     equ 48
H_SOFF    equ 52
H_SYNC    equ 56
H_POS     equ 60
H_SCR     equ 64
H_AT      equ 68
H_PTS     equ 72
H_NEXT    equ 76
* a requested picture is not shown yet; clock at the last shown picture
H_BUSY    equ 80
H_SEEN    equ 82
* open paths of this device; the block that stands in for its own storage
H_USES    equ 86
H_ROOM    equ 88
HALF      equ 92

S_VID     equ $30
S_AUD     equ S_VID+HALF
* the picture memory the original asks for at a play is not given back yet
S_HELD    equ S_AUD+11
S_PLACE   equ S_AUD+HALF
S_HOLDON  equ S_PLACE+1
S_HOLD    equ S_PLACE+2
S_SIX     equ S_PLACE+6
* the last play was aborted
S_STOP    equ S_PLACE+7
* lines and pixels of the window last placed, as the chip takes them
S_SIZE    equ S_PLACE+8
* the sound rests with the pictures, so an empty sound decoder is no event: bit 0 a pause, bit 7 a speed without sound
S_QUIET   equ S_SIZE+4
* the process that waits for the next picture
S_WAKE    equ S_SIZE+6
* the timer runs
S_TIMED   equ S_SIZE+5
* the made data module and the linked filler
S_SYNC    equ S_SIZE+8
S_PART    equ S_SIZE+12
* the half whose device came first and so has the kernel's storage; for pictures the made module holds the rest of it
S_HOME    equ S_SIZE+16
* packs from memory that still go in the play's first timer turn
S_MORE    equ S_SIZE+20
* this play or jump has shown a picture
S_SHOWN   equ S_SIZE+21
* a window refused as too far a scroll, and that there is one
S_LATE    equ S_SIZE+22
S_WANT    equ S_SIZE+24
* the original's sizes (seen in call logs), so that a title's own memory lands at the same place
STATIC    equ $1B4
ROOM_A    equ $1C0
ROOM_V    equ $1E0
REST      equ ROOM_V-ROOM_A
TAB_V     equ MD_HEAD+16*64
TAB_A     equ MD_HEAD+16*32

entries   dc.w init,noio,noio,getstat,setstat,term,0

noio      move.w #E_UNKSVC,d1
          ori #1,ccr
          rts

* a2 is cleared storage, shared by both devices as they have one port address
init      movem.l d2-d3/d7/a3-a4,-(sp)
          move.b #IMPEG,S_SIX(a2)
          lea S_VID(a2),a3
          lea S_AUD(a2),a4
          move.l a4,H_OTHER(a3)
          move.l a3,H_OTHER(a4)
          move.w #1,H_AUD(a4)
          move.l a4,S_HOME(a2)
          tst.b M_TYP(a1)
          bne.s .irqs
          move.l a3,S_HOME(a2)
.irqs     lea irq(pc),a0
          move.w #VEC_V,d0
          moveq #$40,d1
          movea.l #FMV,a3
          os9 F_IRQ
          bcs .out
          lea irq(pc),a0
          move.w #VEC_A,d0
          moveq #$40,d1
          movea.l #FMA,a3
          os9 F_IRQ
          bcs.s .out
          move.w #VEC_V*8,V_IVEC
          tst.b S_SIX(a2)
          bne.s .six
          move.w #VEC_A,A_IVEC
.six      bsr.s ticking
.both     move.w #A_STOP,A_CMD
          move.w #0,V_TIMER
          move.w #$072F,V_IER
          bsr.s modules
          moveq #0,d1
.out      movem.l (sp)+,d2-d3/d7/a3-a4
          rts

* makes the original's data module and holds a fifth module of the cartridge, so the module directory is walked as fast (call logs)
modules   movem.l d0/a0-a3,-(sp)
          movea.l a2,a3
          lea syncname(pc),a0
          moveq #$20,d0
          lea S_AUD(a3),a1
          cmpa.l S_HOME(a3),a1
          beq.s .size
          moveq #$20+REST,d0
.size     move.w #$A000,d1
          moveq #$3F,d2
          os9 F_DatMod
          bcs.s .part
          move.l a2,S_SYNC(a3)
.part     lea partname(pc),a0
          moveq #0,d0
          moveq #0,d1
          os9 F_Link
          bcs.s .out
          move.l a2,S_PART(a3)
.out      movem.l (sp)+,d0/a0-a3
          rts
syncname  dc.b "AVSYNC00",0
partname  dc.b "ocfill1",0
          even

* lets the audio half's timer interrupt, which feeds both
ticking   move.w #$011F,A_IER
          tst.b S_SIX(a2)
          beq.s .out
          move.w #$091F,A_IER
.out      rts

term      movem.l a3,-(sp)
          move.w #0,V_IER
          move.w #0,A_IER
          move.w #VEC_V,d0
          suba.l a0,a0
          os9 F_IRQ
          move.w #VEC_A,d0
          suba.l a0,a0
          os9 F_IRQ
          movea.l a2,a3
          move.l S_SYNC(a3),d0
          bsr.s .drop
          move.l S_PART(a3),d0
          bsr.s .drop
          movea.l a3,a2
          movem.l (sp)+,a3
          moveq #0,d1
          rts
.drop     beq.s .gone
          movea.l d0,a2
          os9 F_UnLink
.gone     rts

* d0 = function code; the routines leave their error in d1. d2 last code of the table, d3 first code of the audio half
getstat   movem.l d2-d7/a2-a4,-(sp)
          movea.l PD_DEV(a1),a0
          movea.l V_STAT(a0),a2
          lea S_VID(a2),a3
          lea gets(pc),a0
          move.w d0,d4
          subi.w #$130,d4
          moveq #$0A,d2
          moveq #$08,d3
          bra.s dispatch
* an abort without a play, which titles poll, is answered at once
setstat   cmpi.w #$100,d0
          beq.s .video
          cmpi.w #$11E,d0
          bne.s .full
          tst.b PD_TYP(a1)
          beq.s .full
          movea.l PD_DEV(a1),a0
          movea.l V_STAT(a0),a0
          tst.b S_AUD+H_PLAY(a0)
          bne.s .full
          bra.s .none
.video    tst.b PD_TYP(a1)
          bne.s .full
          movea.l PD_DEV(a1),a0
          movea.l V_STAT(a0),a0
          tst.b S_VID+H_PLAY(a0)
          bne.s .full
* as long as the original takes
.none     moveq #IDLEWORK,d0
.wait     dbra d0,.wait
          move.w #E_ABORT,d1
          ori #1,ccr
          rts
.full     movem.l d2-d7/a2-a4,-(sp)
          movea.l PD_DEV(a1),a0
          movea.l V_STAT(a0),a2
          lea S_VID(a2),a3
          lea sets(pc),a0
          move.w d0,d4
          subi.w #$100,d4
          moveq #$26,d2
          moveq #$1E,d3
dispatch  cmp.w d2,d4
          bhi.s halves
          tst.b PD_TYP(a1)
          bne.s .audio
          cmp.w d3,d4
          bcc.s nocall
          bra.s .look
.audio    lea S_AUD(a2),a3
          cmp.w d3,d4
          bcs.s nocall
.look     add.w d4,d4
          move.w 0(a0,d4.w),d4
          bne.s enter
nocall    move.w #E_UNKSVC,d1
          bra.s leave
halves    move.w #openpath-entries,d4
          cmpi.w #X_OPEN,d0
          beq.s .half
          move.w #closepath-entries,d4
          cmpi.w #X_CLOSE,d0
          bne.s nocall
.half     tst.b PD_TYP(a1)
          beq.s enter
          lea S_AUD(a2),a3
enter     move.w sr,-(sp)
          ori #$700,sr
          moveq #0,d1
          lea entries(pc),a0
          jsr 0(a0,d4.w)
          move.w (sp)+,sr
leave     tst.w d1
          beq.s .ok
          ori #1,ccr
.ok       movem.l (sp)+,d2-d7/a2-a4
          rts

* by function code from the first one of each table, 0 without a call; the names are those of IX.8.2
gets      dc.w create-entries,info-entries,status-entries,0,0,0,0,0,create-entries,status-entries,info-entries
sets      dc.w abort-entries,bcolor-entries,chspeed-entries,closemap-entries,conceal-entries,continue-entries
          dc.w freeze-entries,hide-entries,imgsize-entries,setloop-entries,next-entries,off-entries
          dc.w org-entries,pause-entries,play-entries,pos-entries,release-entries,selstrm-entries
          dc.w show-entries,trigger-entries,window-entries,0,0,0,0,0,0,0,0,0
          dc.w abort-entries,closemap-entries,cntrl-entries,continue-entries,setloop-entries,pause-entries
          dc.w play-entries,release-entries,trigger-entries

openpath  clr.w PD_Signal(a1)
          tst.w H_USES(a3)
          bne.s .more
          movea.l a2,a4
          cmpa.l S_HOME(a4),a3
          beq.s .table
          bsr.s roomsize
          os9 F_SRqMem
          bcs.s .out
          move.l a2,H_ROOM(a3)
.table    bsr.s newtable
          bcs.s .full
          move.l a2,H_TAB(a3)
          bsr notefree
          movea.l a4,a2
          moveq #0,d1
.more     addq.w #1,H_USES(a3)
          rts
.full     move.w d1,-(sp)
          bsr.s noroom
          move.w (sp)+,d1
.out      movea.l a4,a2
          rts

roomsize  move.l #ROOM_V,d0
          tst.w H_AUD(a3)
          beq.s .out
          move.w #ROOM_A,d0
.out      rts

tabsize   move.l #TAB_V,d0
          tst.w H_AUD(a3)
          beq.s .out
          move.w #TAB_A,d0
.out      rts

* a2 = an empty table for 16 maps; carry and d1 without memory
newtable  bsr.s tabsize
          os9 F_SRqMem
          bcs.s .out
          movea.l a2,a0
          moveq #MD_HEAD-57,d0
.clear    clr.w (a0)+
          dbra d0,.clear
          bsr.s tabsize
          move.l d0,MD_ALLOC(a2)
          lea MD_PATHS(a2),a0
          moveq #15,d0
.one      move.w #$FFFF,(a0)+
          dbra d0,.one
.out      rts

* gives back the block that stands in for the device's own storage
noroom    move.l H_ROOM(a3),d0
          beq.s .out
          movea.l d0,a2
          bsr.s roomsize
          os9 F_SRtMem
          clr.l H_ROOM(a3)
.out      rts

* the last use of a path ends its play, frees its maps and gives the decoder back
closepath tst.b H_PLAY(a3)
          beq.s .maps
          cmpa.l H_PD(a3),a1
          bne.s .maps
          move.w #FAILED,d3
          bsr endplay
.maps     move.l H_TAB(a3),d1
          move.w PD_PD(a1),d2
.tables   movea.l d1,a0
          move.l MD_NEXT(a0),d1
          lea MD_PATHS(a0),a0
          moveq #15,d0
.one      cmp.w (a0)+,d2
          bne.s .next
          move.w #$FFFF,-2(a0)
.next     dbra d0,.one
          tst.l d1
          bne.s .tables
          bsr notefree
* the last close of both devices takes long enough by itself
          movea.l H_OTHER(a3),a0
          tst.w H_USES(a0)
          beq.s .quick
          moveq #W_CLOSE,d0
          bsr linger
.quick    cmpa.l H_OWN(a3),a1
          bne.s .out
          clr.l H_OWN(a3)
          clr.b H_ON(a3)
          tst.w H_AUD(a3)
          bne.s .out
          bsr place
          clr.b S_HELD(a2)
.out      subq.w #1,H_USES(a3)
          bne.s .kept
          movea.l a2,a4
          movea.l H_TAB(a3),a2
.table    move.l MD_NEXT(a2),-(sp)
          bsr tabsize
          os9 F_SRtMem
          movea.l (sp)+,a2
          move.l a2,H_TAB(a3)
          bne.s .table
          bsr noroom
          movea.l a4,a2
.kept     moveq #0,d1
          rts

* the map the title names in d2: a0 its descriptor, d7 its number; an unknown one ends the call
getmap    move.w R_D2+2(a5),d7
          beq.s .bad
          bsr.s locate
          beq.s .bad
          cmpi.w #$FFFF,MD_PATHS(a0,d0.w)
          bne.s mapadr
.bad      move.w #E_UNID,d1
          addq.l #4,sp
          rts

* d7 = map number: a0 the table of 16 that holds it, d0 twice its place there; equal: no such table
locate    move.l H_TAB(a3),d0
          move.w d7,-(sp)
.table    movea.l d0,a0
          cmpi.w #16,(sp)
          bls.s .here
          subi.w #16,(sp)
          move.l MD_NEXT(a0),d0
          bne.s .table
          addq.l #2,sp
          moveq #0,d0
          rts
.here     moveq #0,d0
          move.w (sp)+,d0
          subq.w #1,d0
          add.w d0,d0
          cmpa.w #0,a0
          rts

* d7 = map number, a0 = its descriptor
mapadr    bsr.s locate
          lsl.w #4,d0
          tst.w H_AUD(a3)
          bne.s .small
          add.w d0,d0
.small    lea MD_HEAD(a0,d0.w),a0
          rts

* the map of the play in progress
playmap   move.w H_MAP(a3),d7
          bra.s mapadr

* d7 = first free map or 0, kept in the head of the table
notefree  moveq #1,d7
.look     bsr.s locate
          beq.s .none
          cmpi.w #$FFFF,MD_PATHS(a0,d0.w)
          beq.s .found
          addq.w #1,d7
          bra.s .look
.none     moveq #0,d7
          suba.l a0,a0
          bra.s .set
.found    bsr.s mapadr
.set      move.l a0,d0
          movea.l H_TAB(a3),a0
          move.w d7,MD_FREEID(a0)
          move.l d0,MD_FREE(a0)
          movea.l d0,a0
          tst.w d7
          rts

* any type goes, and a full table gets a next one (the test title with 300 maps)
create    move.w R_D2+2(a5),d2
          bsr.s notefree
          bne.s .room
          movea.l a2,a4
          bsr newtable
          bcs.s .full
          movea.l H_TAB(a3),a0
.last     move.l MD_NEXT(a0),d0
          beq.s .link
          movea.l d0,a0
          bra.s .last
.link     move.l a2,MD_NEXT(a0)
          movea.l a4,a2
          bsr.s notefree
.room     movea.l a0,a4
          moveq #7,d0
          tst.w H_AUD(a3)
          bne.s .clear
          moveq #15,d0
.clear    clr.l (a4)+
          dbra d0,.clear
          move.w d7,(a0)
          move.w d2,MD_TYPE(a0)
          tst.w H_AUD(a3)
          beq.s .path
          move.l #MUTED,MD_ATT(a0)
.path     bsr locate
          move.w PD_PD(a1),MD_PATHS(a0,d0.w)
          moveq #0,d2
          move.w d7,d2
          move.w d2,R_D0+2(a5)
          bsr notefree
          rts
.full     movea.l a4,a2
          rts

info      bsr getmap
          move.l a0,R_A0(a5)
          rts

closemap  bsr getmap
          tst.b H_PLAY(a3)
          beq.s .free
          cmp.w H_MAP(a3),d7
          bne.s .free
          move.w d7,-(sp)
          move.w #FAILED,d3
          bsr endplay
          move.w (sp)+,d7
.free     bsr locate
          move.w #$FFFF,MD_PATHS(a0,d0.w)
          bsr notefree
          moveq #0,d1
          rts

* the original takes any map here (the test title, both boards)
conceal   rts

abort     tst.b H_PLAY(a3)
          beq.s .none
          move.w #FAILED,d3
          bsr endplay
          moveq #0,d1
          rts
.none     move.w #E_ABORT,d1
          rts

release   cmpa.l H_OWN(a3),a1
          bne bmode
          move.w #FAILED,d3
          bsr endplay
          clr.l H_OWN(a3)
          clr.b H_ON(a3)
          tst.w H_AUD(a3)
          bne.s nowait
          bsr place
          clr.b S_HELD(a2)
          moveq #2,d2
* the original returns after the second field end from here (call logs, eight films on both boards); no longer than SYNCS turns
fields    move.w #SYNCS,d3
          move.b DISPLAY,d4
.turn     moveq #1,d0
          os9 F_Sleep
          move.b DISPLAY,d0
          eor.b d4,d0
          btst #5,d0
          beq.s .same
          eor.b d0,d4
          subq.w #1,d2
          beq.s .done
.same     dbra d3,.turn
.done     moveq #W_RELEASE,d0
          bsr linger
nowait    moveq #0,d1
          rts

trigger   move.w R_D3+2(a5),PD_Signal(a1)
          rts

setloop   bsr getmap
          btst #0,MD_TYPE+1(a0)
          bne bmode
          tst.b H_PLAY(a3)
          beq.s .free
          cmp.w H_MAP(a3),d7
          bne.s .free
          tst.w H_SYNC(a3)
          bpl bmode
          move.l H_SIZE(a3),d0
          cmp.l R_D3(a5),d0
          bls illprm
          cmp.l R_D4(a5),d0
          bcs illprm
* without a play the range counts at the next one, not here, and never with a count of 0 (test title)
.free     move.l R_D3(a5),MD_STLOOP(a0)
          move.l R_D4(a5),MD_ENLOOP(a0)
          move.w R_D5+2(a5),MD_LPCNT(a0)
          move.w R_D5+2(a5),MD_LCNTR(a0)
          rts

illprm    move.w #E_ILLPRM,d1
          rts
bmode     move.w #E_BMODE,d1
          rts
devbsy    move.w #E_DEVBSY,d1
          rts

play      bsr getmap
          tst.l R_A1(a5)
          beq illprm
          btst #0,MD_TYPE+1(a0)
          beq.s .memory
          tst.l R_D4(a5)
          bne illprm
          bra.s .fits
.memory   move.l R_D4(a5),d0
          beq illprm
          tst.w MD_LPCNT(a0)
          beq.s .fits
          cmp.l MD_STLOOP(a0),d0
          bls illprm
          cmp.l MD_ENLOOP(a0),d0
          bcs illprm
* pages of still pictures: this hardware has the first one only
.fits     tst.w H_AUD(a3)
          bne.s .sync
          btst #3,MD_TYPE(a0)
          beq.s .sync
          move.b MD_TYPE(a0),d0
          andi.b #$F0,d0
          bne illprm
* the play in progress ends before the sound path is looked at (the test title with the original)
.sync     tst.b H_PLAY(a3)
          beq.s .path
          cmpa.l H_PD(a3),a1
          bne devbsy
          tst.w H_SYNC(a3)
          bpl devbsy
          move.w d7,-(sp)
          move.w #FAILED,d3
          bsr endplay
          move.w (sp)+,d7
          bsr mapadr
* errors of the original for the sound path: no such path, our own, one without a play
.path     move.w R_D6+2(a5),d0
          bmi.s .begin
          movea.l H_OTHER(a3),a4
          tst.b H_PLAY(a4)
          bne.s .begin
          move.w #E_BPNUM,d1
          cmpi.w #32,d0
          bhs.s .err
          cmp.w R_D0+2(a5),d0
          beq bmode
          move.w #E_PERMIT,d1
.err      rts
.begin    bsr ticking
          move.l a1,H_PD(a3)
          move.l a1,H_OWN(a3)
          move.w d7,H_MAP(a3)
          move.w d7,H_LAST(a3)
          clr.w H_STAT(a3)
          clr.b H_PAUS(a3)
          clr.b H_FRZ(a3)
          move.w 8(a1),H_PID(a3)
          move.l R_A1(a5),H_DATA(a3)
          move.l R_D4(a5),H_SIZE(a3)
          move.l R_A4(a5),H_ASY(a3)
          move.w R_D6+2(a5),H_SYNC(a3)
          move.l R_D7(a5),H_SOFF(a3)
          clr.l H_SPEED(a3)
          clr.w H_BUSY(a3)
          move.l A_CLOCK,d0
          subi.l #$1000000,d0
          move.l d0,H_SEEN(a3)
          bsr nofeed
          move.l R_A1(a5),d0
          tst.l R_D4(a5)
          beq.s .from
          move.l R_D3(a5),d0
          tst.w MD_LPCNT(a0)
          beq.s .from
          cmp.l MD_STLOOP(a0),d0
          bhs.s .from
          move.l MD_STLOOP(a0),d0
.from     move.l d0,H_POS(a3)
          st H_PLAY(a3)
          tst.w H_AUD(a3)
          bne .sound
          move.l R_D5(a5),d0
          beq.s .rate
          bsr synced
          sne d0
          andi.b #$80,d0
          or.b d0,S_QUIET(a2)
          move.l R_D5(a5),d0
.rate     btst #3,MD_TYPE(a0)
          beq.s .speed
          move.l #SINGLE,d0
.speed    move.l d0,H_SPEED(a3)
          move.l d0,MD_SPEED(a0)
          st H_ON(a3)
          move.w #$0F2F,V_IER
          move.w #C_STOP,V_CMD
          move.w MD_STREAM(a0),V_STREAM
* decoding goes on before the play starts: with no data for three fields the chip shows the first picture
          move.w #C_DECODE,V_CMD
          clr.b S_STOP(a2)
          bsr fit
          bsr place
* the original asks for its picture memory at a play that finds none held, 5 lines (call logs, 20 plays)
          moveq #W_PLAY,d0
          tst.b S_HELD(a2)
          beq.s .ask
          moveq #W_HELD,d0
.ask      st S_HELD(a2)
          bsr linger
* a play of pictures starts the timer and a resting sound decoder anew, one of sound leaves them as they run (phase of the signals and sound events, call logs)
          tst.b S_AUD+H_PLAY(a2)
          bne.s .timer
          move.w #A_STOP,A_CMD
.timer    move.w #TICKS,V_TIMER
          st S_TIMED(a2)
          moveq #0,d1
          rts
.sound    clr.b S_QUIET(a2)
          move.w MD_STREAM(a0),A_STREAM
          move.w #A_ARM,A_CMD
          bsr attenuate
          tst.w H_SYNC(a3)
          bmi.s .ours
          moveq #W_SYNC,d0
          bsr linger
.ours     tst.b S_TIMED(a2)
          beq.s .timer
          moveq #0,d1
          rts

cntrl     bsr getmap
          move.l R_D3(a5),MD_ATT(a0)
          move.w R_D4+2(a5),d2
          andi.w #$1F,d2
          move.w d2,MD_STREAM(a0)
          tst.b H_PLAY(a3)
          beq.s .out
          cmp.w H_MAP(a3),d7
          bne.s .out
          move.w d2,A_STREAM
          bsr attenuate
.out      moveq #0,d1
          rts

* any size and any rate, the original checks neither (the test title, 58 calls)
selstrm   bsr getmap
          move.l R_D4(a5),MD_IMGSZ(a0)
          move.b R_D5+3(a5),MD_PICRT(a0)
          move.w R_D3+2(a5),d2
          andi.w #$F,d2
          move.w d2,MD_STREAM(a0)
          move.w d2,V_STREAM
          rts

imgsize   tst.b H_PLAY(a3)
          bne bmode
          bsr getmap
* any size, but only these rates (the test title, both boards)
          move.b R_D5+3(a5),d5
          moveq #5,d2
.rate     cmp.b sizerates(pc,d2.w),d5
          dbeq d2,.rate
          bne illprm
          move.l R_D4(a5),MD_IMGSZ(a0)
          move.b d5,MD_PICRT(a0)
          rts
sizerates dc.b 23,24,25,28,29,30

window    bsr getmap
          move.w R_D3(a5),d2
          move.w R_D4(a5),d3
          move.w MD_IMGSZ(a0),d4
          bsr clip
          bne illprm
          move.w d2,d5
          move.w d3,d6
          swap d5
          swap d6
          move.w R_D3+2(a5),d2
          move.w R_D4+2(a5),d3
          move.w MD_IMGSZ+2(a0),d4
          bsr clip
          bne illprm
          move.w d2,d5
          move.w d3,d6
          lea MD_DECOFF(a0),a0
          move.l d5,d2
          bsr far
          bne.s .late
          lea MD_DECWIN-MD_DECOFF(a0),a0
          move.l d6,d2
          bsr far
          bne.s .late
          clr.b S_LATE(a2)
          move.l d6,(a0)
          move.l d5,MD_DECOFF-MD_DECWIN(a0)
          move.l d6,R_D0(a5)
          move.l d5,R_D3(a5)
          moveq #1,d5
          bra moved
.late     st S_LATE(a2)
          move.l d5,S_WANT(a2)
          move.l d6,S_WANT+4(a2)
          bra illprm

* the original keeps a refused window in the map, and it counts from the next Show, BColor, Org or Pos that is no scroll (the test title, 44 windows)
late      tst.b S_LATE(a2)
          beq.s .out
          movem.l d0/d7/a0,-(sp)
          clr.b S_LATE(a2)
          bsr playmap
          move.l S_WANT(a2),MD_DECOFF(a0)
          move.l S_WANT+4(a2),MD_DECWIN(a0)
          movem.l (sp)+,d0/d7/a0
.out      rts

* a play starts with a window no larger than the picture selected for the map a0 (the test title with the original)
fit       tst.l MD_IMGSZ(a0)
          beq.s .out
          move.w MD_DECOFF(a0),d2
          move.w MD_DECWIN(a0),d3
          move.w MD_IMGSZ(a0),d4
          bsr.s cut
          move.w d3,MD_DECWIN(a0)
          move.w MD_DECOFF+2(a0),d2
          move.w MD_DECWIN+2(a0),d3
          move.w MD_IMGSZ+2(a0),d4
          bsr.s cut
          move.w d3,MD_DECWIN+2(a0)
.out      rts

cut       bsr.s clip
          bne.s .none
          tst.w d3
          bpl.s .out
.none     moveq #0,d3
.out      rts

* offset d2 and size d3 against the picture d4, all 16 bits with a sign; not equal: refused, the offset at or past the picture or before its start by more than the size (the test title, 66 windows on both boards)
clip      tst.w d2
          bpl.s .in
          add.w d2,d3
          bmi.s .no
          moveq #0,d2
          rts
.in       beq.s .fits
          cmp.w d4,d2
          bge.s .no
.fits     add.w d2,d3
          cmp.w d4,d3
          ble.s .part
          move.w d4,d3
.part     sub.w d2,d3
          cmp.w d0,d0
          rts
.no       moveq #1,d4
          rts

bcolor    bsr getmap
          move.l R_D3(a5),MD_BCOL(a0)
          bsr late
          bra placelate
org       bsr getmap
          lea MD_SCRORG(a0),a0
          bra.s scroll
pos       bsr getmap
          lea MD_SCROFF(a0),a0
          move.l R_D3(a5),d2
          bsr.s far
          bne illprm
scroll    bsr near
          tst.b R_D5+3(a5)
          bne.s .set
          bsr late
.set      move.l R_D3(a5),(a0)
moved     tst.b S_STOP(a2)
          bne kept
          tst.b H_PLAY(a3)
          beq placenow
          moveq #W_MOVE,d0
          bsr linger
          tst.w d5
          beq placenow
          bra placelate
* Green Book IX.4.4.3.1.4: a scroll of the map in play may change a position or size by less than 16 pixels or lines, d2 the new and (a0) the old pair in halves of them; not equal: too far (the test title, 90 calls on the original)
far       moveq #0,d0
          tst.b R_D5+3(a5)
          beq.s .out
          tst.b H_PLAY(a3)
          beq.s .out
          cmp.w H_MAP(a3),d7
          bne.s .out
          sub.w 2(a0),d2
          bsr.s step
          bcc.s .no
          swap d2
          sub.w (a0),d2
          bsr.s step
          bcs.s .out
.no       moveq #1,d0
.out      tst.w d0
          rts
step      addi.w #31,d2
          cmpi.w #63,d2
          rts
* Green Book IX.8.2.3.1.16: with the scroll flag such a move does not wait for the next picture; d5 = 0 for that
near      moveq #1,d5
          tst.b R_D5+3(a5)
          beq.s .out
          move.w R_D3(a5),d2
          sub.w (a0),d2
          bsr.s step
          bcc.s .out
          move.w R_D3+2(a5),d2
          sub.w 2(a0),d2
          bsr.s step
          bcc.s .out
          moveq #0,d5
.out      rts
show      st H_SHOWN(a3)
          bsr late
          moveq #W_SHOW,d0
          bsr linger
          tst.b S_STOP(a2)
          beq.s placelate
          tst.b H_ON(a3)
          beq.s kept
          move.l S_SIZE(a2),d0
          bra.s cover
hide      clr.b H_SHOWN(a3)
          bra.s gone
off       clr.b H_ON(a3)
gone      moveq #0,d0
          tst.b S_STOP(a2)
          bne.s cover
placenow  bsr place
* after an abort the last picture keeps its window; new values count from the next play (the test title with the original)
kept      moveq #0,d1
          rts
* the last picture hidden (d0 = 0) or shown again, in the place it had
cover     move.l d0,V_WINDOW+4
          move.w #8,V_VIDCMD
          bra.s kept

* d0 = lines to spend
linger    move.w #PERLINE,d1
.one      dbra d1,.one
          subq.w #1,d0
          bne.s linger
          moveq #0,d1
          rts

* while pictures come the new values count from the next one
placelate tst.b S_STOP(a2)
          bne kept
          tst.b H_PLAY(a3)
          beq placenow
          move.b H_PAUS(a3),d0
          or.b H_FRZ(a3),d0
          bne.s placenow
          tst.b H_START(a3)
          beq placenow
          st S_PLACE(a2)
          moveq #0,d1
          rts

* the window of the shown map to the chip, half pixels and lines to whole ones; a hidden one has no size
place     movem.l d0-d3/d7/a0/a3-a4,-(sp)
          clr.b S_PLACE(a2)
          lea S_VID(a2),a3
          lea V_WINDOW,a4
          moveq #0,d3
          move.w H_LAST(a3),d7
          bne.s .map
          clr.l (a4)+
          clr.l (a4)+
          clr.l (a4)+
          bra.s .border
.map      bsr mapadr
          move.w MD_SCRORG+2(a0),d0
          add.w MD_SCROFF+2(a0),d0
          asr.w #1,d0
          move.w d0,(a4)+
          move.w MD_SCRORG(a0),d0
          add.w MD_SCROFF(a0),d0
          asr.w #1,d0
          move.w d0,(a4)+
          move.w MD_DECWIN+2(a0),d0
          move.w MD_DECWIN(a0),d1
          asr.w #1,d0
          bpl.s .wide
          moveq #0,d0
.wide     asr.w #1,d1
          bpl.s .high
          moveq #0,d1
.high     move.w d0,S_SIZE(a2)
          move.w d1,S_SIZE+2(a2)
          tst.b H_SHOWN(a3)
          beq.s .none
          tst.b H_ON(a3)
          bne.s .size
.none     moveq #0,d0
          moveq #0,d1
.size     move.w d0,(a4)+
          move.w d1,(a4)+
          move.w MD_DECOFF+2(a0),d0
          asr.w #1,d0
          move.w d0,(a4)+
          move.w MD_DECOFF(a0),d0
          asr.w #1,d0
          move.w d0,(a4)+
          move.l MD_BCOL(a0),d3
.border   moveq #0,d0
          swap d3
          move.b d3,d0
          move.w d0,V_BORDER
          swap d3
          move.w d3,d0
          lsr.w #8,d0
          move.w d0,V_BORDER+2
          moveq #0,d0
          move.b d3,d0
          move.w d0,V_BORDER+4
          move.w #8,V_VIDCMD
          movem.l (sp)+,d0-d3/d7/a0/a3-a4
          rts

* levels of the map in use, or silence: left to left, left to right, right to right, right to left
attenuate movem.l d0-d3/d7/a0/a3,-(sp)
          lea S_AUD(a2),a3
          move.l #$80808080,d3
          tst.b H_PLAY(a3)
          beq.s .level
          bsr playmap
          move.l MD_ATT(a0),d3
.level    tst.b S_SIX(a2)
          bne.s .six
          move.w #1,A_INDEX
          move.w #$90,A_DATA
          move.w #7,A_INDEX
          moveq #0,d0
          move.w d3,d0
          lsr.w #8,d0
          move.w d0,A_DATA
          move.l d3,d0
          swap d0
          andi.w #$FF,d0
          move.w d0,A_DATA
          moveq #0,d0
          move.b d3,d0
          move.w d0,A_DATA
          rol.l #8,d3
          moveq #0,d0
          move.b d3,d0
          move.w d0,A_DATA
          bra.s .out
* the 490's has steps of 2 dB, in the order LL, LR, RL, RR
.six      rol.l #8,d3
          bsr.s .step
          move.b d0,d1
          lsl.w #8,d1
          rol.l #8,d3
          bsr.s .step
          move.b d0,d1
          move.w d1,A_ATT
          rol.l #8,d3
          bsr.s .step
          move.b d0,d2
          rol.l #8,d3
          bsr.s .step
          lsl.w #8,d0
          move.b d2,d0
          move.w d0,A_ATT+2
.out      movem.l (sp)+,d0-d3/d7/a0/a3
          rts
.step     moveq #0,d0
          move.b d3,d0
          bmi.s .mute
          addq.w #1,d0
          lsr.w #1,d0
          cmpi.w #$3E,d0
          bls.s .set
          moveq #$3E,d0
.set      rts
.mute     moveq #$3F,d0
          rts

pause     moveq #0,d6
          bra.s halt
freeze    moveq #1,d6
* only normal speed freezes; any speed pauses but single pictures and a scan (the test title, 48 plays on the original)
halt      tst.b H_PLAY(a3)
          beq bmode
          tst.b H_PAUS(a3)
          bne bmode
          tst.b H_FRZ(a3)
          bne bmode
          move.l H_SPEED(a3),d2
          beq.s .may
          tst.w d6
          bne bmode
          cmpi.l #$7FFFFFFE,d2
          bhi bmode
.may      tst.w d6
          beq.s .clock
          st H_FRZ(a3)
          bra.s .chip
.clock    bsr.s onemore
          tst.b H_PLAY(a3)
          beq.s .out
          bsr synced
          sne d5
          tst.w H_AUD(a3)
          sne d6
          or.b d5,d6
          andi.b #1,d6
          or.b d6,S_QUIET(a2)
          bsr.s stopclock
          tst.b d5
          beq.s .chip
          move.l a3,-(sp)
          movea.l H_OTHER(a3),a3
          bsr.s stopclock
          movea.l (sp)+,a3
          move.w #C_PAUSE,V_CMD
.chip     tst.w H_AUD(a3)
          bne.s .out
          move.w #C_PAUSE,V_CMD
.out      moveq #0,d1
          rts

* a film from disc pauses after the next picture, or after 0.35 s without one; one from memory at once (call logs of both boards)
onemore   tst.w H_AUD(a3)
          bne.s .out
          tst.l H_SIZE(a3)
          bne.s .memory
          tst.b H_START(a3)
          beq.s .out
          movem.l d0-d1/a0-a1,-(sp)
          move.w 8(a1),S_WAKE(a2)
          move.l #$80000059,d0
          os9 F_Sleep
          clr.w S_WAKE(a2)
          movem.l (sp)+,d0-d1/a0-a1
.out      rts
* (288 pauses on both boards)
.memory   moveq #W_PAUSE,d0
          bra linger

stopclock bsr clock
          beq.s .none
          move.l d0,H_SCR(a3)
          move.l A_CLOCK,H_AT(a3)
.none     st H_PAUS(a3)
          rts

* not equal while both halves play and one names the other
synced    move.l a4,-(sp)
          movea.l H_OTHER(a3),a4
          tst.b H_PLAY(a3)
          beq.s .no
          tst.b H_PLAY(a4)
          beq.s .no
          tst.w H_SYNC(a3)
          bpl.s .yes
          tst.w H_SYNC(a4)
          bpl.s .yes
.no       moveq #0,d0
          bra.s .out
.yes      moveq #1,d0
.out      movea.l (sp)+,a4
          tst.w d0
          rts

continue  tst.b H_PLAY(a3)
          beq bmode
          tst.b H_FRZ(a3)
          beq.s .held
          clr.b H_FRZ(a3)
          bra.s .chip
.held     tst.b H_PAUS(a3)
          beq bmode
          bsr.s startclock
          bsr.s synced
          beq.s .chip
          move.l a3,-(sp)
          movea.l H_OTHER(a3),a3
          bsr.s startclock
          movea.l (sp)+,a3
          lea S_VID(a2),a0
          tst.b H_START(a0)
          beq.s .out
          move.w #C_CONT,V_CMD
          bra.s .out
.chip     tst.w H_AUD(a3)
          bne.s .out
          tst.b H_START(a3)
          beq.s .out
          move.w #C_CONT,V_CMD
.out      moveq #W_GO,d0
          bra linger

startclock clr.b H_PAUS(a3)
          move.l A_CLOCK,H_AT(a3)
          rts

* speeds: 0 normal, 2 to 8 slow, $7FFFFFFF single pictures, bit 31 scan
chspeed   tst.b H_PLAY(a3)
          beq bmode
          tst.b H_FRZ(a3)
          bne bmode
* the original takes any speed (test title: 1 and 9)
          move.l R_D5(a5),d2
          bmi.s .take
          tst.l H_SPEED(a3)
          bpl.s .take
* out of scan mode the play starts again at the given place (Green Book IX.8.2.3.1.3)
          move.l d2,H_SPEED(a3)
          bsr playmap
          move.l d2,MD_SPEED(a0)
          clr.b S_HOLDON(a2)
          clr.w H_BUSY(a3)
* the clock of a sound that was dropped meanwhile says nothing about the new place
          bsr synced
          beq jump
          clr.b S_AUD+H_CLKON(a2)
          bra jump
.take     tst.l d2
          beq.s .normal
          bsr synced
          sne d0
          andi.b #$80,d0
          or.b d0,S_QUIET(a2)
.normal   bsr clock
          beq.s .none
          move.l d0,H_SCR(a3)
          move.l A_CLOCK,H_AT(a3)
.none     move.l d2,H_SPEED(a3)
          bsr playmap
          move.l d2,MD_SPEED(a0)
          clr.b S_HOLDON(a2)
          tst.l d2
          bmi.s .scan
          move.l R_A1(a5),d0
          beq.s .same
          move.l d0,H_NEXT(a3)
.same     tst.b H_START(a3)
          beq.s .out
          cmpi.l #SINGLE,d2
          beq.s .out
          move.w #C_CONT,V_CMD
.out      moveq #W_GO,d0
          bra linger
* no more pictures until the title asks for one (Star Trek II)
.scan     tst.b H_START(a3)
          beq.s .out
          move.w #C_PAUSE,V_CMD
          bra.s .out

next      tst.b H_PLAY(a3)
          beq bmode
          move.l H_SPEED(a3),d2
          bmi.s .may
          cmpi.l #SINGLE,d2
          bne bmode
          bsr playmap
          btst #3,MD_TYPE(a0)
          beq.s .may
          tst.b R_D2+3(a5)
          bne illprm
* busy until the picture asked for before is there
.may      tst.b H_BUSY(a3)
          bne devbsy
          st H_BUSY(a3)
          tst.l d2
          bmi.s jump
          tst.b H_START(a3)
          beq.s .first
          move.w #C_CONT,V_CMD
          rts
* with data there the first single picture does not wait for its time (call logs of both boards, 12 waits)
.first    tst.b H_HAVEPT(a3)
          beq.s .wait
          bsr startnow
.wait     moveq #0,d1
          rts
jump      move.w #C_STOP,V_CMD
          move.w #C_DECODE,V_CMD
          bsr nofeed
          move.w #$0F2F,V_IER
          move.l R_A1(a5),d0
          tst.l H_SIZE(a3)
          beq.s .set
          move.l R_D3(a5),d0
.set      move.l d0,H_POS(a3)
          rts

* the clock and position of the play in progress
status    tst.b H_PLAY(a3)
          bne.s .on
          move.w #E_NOPLAY,d1
          rts
.on       bsr playmap
          moveq #0,d0
          move.w d7,d0
          move.l d0,R_D0(a5)
          move.l R_A0(a5),d0
          beq.s .out
          movea.l d0,a4
          bsr clock
          bne.s .clk
          moveq #-1,d0
.clk      move.l d0,d5
          moveq #0,d6
          tst.l H_SIZE(a3)
          beq.s .disc
          move.l H_POS(a3),d6
.disc     tst.w H_AUD(a3)
          bne.s .sound
          move.w MD_LCNTR(a0),(a4)+
          move.l d6,(a4)+
          tst.b H_START(a3)
          bne.s .run
* nothing decoded yet (Green Book, figure IX.8.8); time code and picture number read 0 (test title)
          moveq #-1,d0
          move.l d0,(a4)+
          move.l d0,(a4)+
          clr.l (a4)+
          clr.w (a4)+
          move.w d0,(a4)+
          move.b d0,(a4)
          move.l d0,2(a4)
          bra.s .out
.run      move.l H_SPEED(a3),(a4)+
          move.l MD_IMGSZ(a0),(a4)+
          move.l MD_TIMECD(a0),(a4)+
          move.w MD_TMPREF(a0),(a4)+
          move.w MD_STREAM(a0),(a4)+
          move.b MD_PICRT(a0),(a4)
          move.l d5,2(a4)
.out      moveq #0,d1
          rts
.sound    move.w MD_STREAM(a0),(a4)+
          move.l MD_ATT(a0),(a4)+
          move.l A_HEAD,d0
          bne.s .head
          moveq #-1,d0
.head     move.l d0,(a4)+
          move.l d6,(a4)+
          move.l d5,(a4)
          moveq #0,d1
          rts

* ends the play of a3; d3 = status for the title's block, FAILED or the end
endplay   tst.b H_PLAY(a3)
          beq .none
          movem.l d0-d4/d7/a0,-(sp)
          clr.b H_PLAY(a3)
          bsr playmap
          clr.l MD_STLOOP(a0)
          clr.l MD_ENLOOP(a0)
          clr.l MD_LPCNT(a0)
          tst.w H_AUD(a3)
          bne.s .mute
          bsr late
          bra.s .block
.mute     move.l #MUTED,MD_ATT(a0)
.block    move.l H_ASY(a3),d0
          beq.s .chip
          movea.l d0,a0
          move.w 2(a0),d1
          cmpi.w #FAILED,d3
          bne.s .over
          move.w d3,(a0)
          move.w #E_ABORT,2(a0)
          bra.s .tell
.over     or.w d3,(a0)
.tell     tst.w d1
          beq.s .chip
          bsr send
.chip     bsr.s nofeed
          tst.w H_AUD(a3)
          bne.s .sound
          clr.b S_HOLDON(a2)
          move.w #C_STOP,V_CMD
          cmpi.w #FAILED,d3
          bne.s .out
          clr.b S_PLACE(a2)
          st S_STOP(a2)
          bra.s .out
.sound    move.w #A_STOP,A_CMD
          bsr attenuate
* the timer counts on without a play, but does not interrupt
.out      movea.l H_OTHER(a3),a0
          tst.b H_PLAY(a0)
          bne.s .kept
          move.w #$062F,V_IER
          moveq #$1F,d0
          tst.b S_SIX(a2)
          beq.s .mask
          move.w #$011F,d0
.mask     move.w d0,A_IER
.kept     movem.l (sp)+,d0-d4/d7/a0
.none     rts

nofeed    tst.w H_AUD(a3)
          bne.s .clear
          move.w #$072F,V_IER
          clr.b S_SHOWN(a2)
.clear    clr.b H_START(a3)
          clr.b H_CLKON(a3)
          clr.b H_HAVEPT(a3)
          clr.b H_DRAIN(a3)
          clr.l H_NEXT(a3)
          clr.l H_POS(a3)
          rts

* signal d1 to the process that plays on a3
send      movem.l d0-d1/a0-a1,-(sp)
          moveq #0,d0
          move.w H_PID(a3),d0
          andi.l #$FFFF,d1
          os9 F_Send
          movem.l (sp)+,d0-d1/a0-a1
          rts

* d0 = decoder clock of a3, 31 bits of 22.5 kHz; equal: not running yet
clock     tst.b H_CLKON(a3)
          beq.s .none
          tst.b H_PAUS(a3)
          bne.s .held
          move.l A_CLOCK,d0
          sub.l H_AT(a3),d0
          lsr.l #1,d0
          tst.w H_AUD(a3)
          bne.s .fast
          tst.b H_START(a3)
          beq.s .fast
          move.l H_SPEED(a3),d1
          subq.l #2,d1
          cmpi.l #6,d1
          bhi.s .fast
          addq.w #2,d1
          move.l d2,-(sp)
          move.l d0,d2
          clr.w d2
          swap d2
          divu d1,d2
          swap d0
          move.w d2,d0
          swap d0
          move.w d0,d2
          divu d1,d2
          move.w d2,d0
          move.l (sp)+,d2
.fast     add.l H_SCR(a3),d0
          bclr #31,d0
          moveq #1,d1
          rts
.held     move.l H_SCR(a3),d0
          moveq #1,d1
          rts
.none     moveq #0,d0
          moveq #0,d1
          rts

* interrupt of either decoder: a2 static storage; carry when it is not ours
irq       movem.l d2-d7/a1/a4-a5,-(sp)
          move.w V_ISR,d6
          move.w A_ISR,d7
          move.w d6,d0
          or.w d7,d0
          bne.s .ours
          movem.l (sp)+,d2-d7/a1/a4-a5
          ori #1,ccr
          rts
.ours     tst.b S_SIX(a2)
          beq.s .same
          bsr impegbits
.same     tst.b S_HOLDON(a2)
          beq.s .events
          move.l A_CLOCK,d0
          sub.l S_HOLD(a2),d0
          bmi.s .events
          clr.b S_HOLDON(a2)
          tst.b S_VID+H_PLAY(a2)
          beq.s .events
          move.b S_VID+H_PAUS(a2),d0
          or.b S_VID+H_FRZ(a2),d0
          bne.s .events
          move.w #C_CONT,V_CMD
.events   lea S_VID(a2),a3
          tst.b H_PLAY(a3)
          beq.s .sound
          move.w d7,-(sp)
          bsr pictures
          move.w (sp)+,d7
.sound    lea S_AUD(a2),a3
          tst.b H_PLAY(a3)
          beq.s .feed
          move.w d7,d4
          andi.w #$1F,d4
          tst.b S_QUIET(a2)
          beq.s .heard
          bclr #3,d4
.heard    tst.w d4
          beq.s .poll
          moveq #0,d5
          bsr report
          move.w d7,d0
          andi.w #9,d0
          beq.s .poll
          tst.b H_DRAIN(a3)
          beq.s .poll
          moveq #1,d3
          bsr endplay
.poll     btst #8,d7
          beq.s .feed
          bsr feed
.feed     lea S_VID(a2),a3
          btst #8,d6
          beq.s .out
.more     bsr feed
          tst.b S_MORE(a2)
          beq.s .out
          subq.b #1,S_MORE(a2)
          bra.s .more
.out      move.w d6,d0
          or.w d7,d0
          btst #8,d0
          beq.s .idle
* and for a timer turn while pictures play
          tst.b S_VID+H_PLAY(a2)
          beq.s .idle
          move.w #TURNWORK,d0
          tst.b S_AUD+H_PLAY(a2)
          beq.s .work
          move.w #TURNBOTH,d0
.work     dbra d0,.work
.idle     movem.l (sp)+,d2-d7/a1/a4-a5
          moveq #0,d1
          rts

* the 490's audio interrupt bits in the 220's places: end 15 to 0, underflow 8 to 3, poll 11 to 8
impegbits move.w d7,d0
          andi.w #$0016,d7
          btst #11,d0
          beq.s .under
          bset #8,d7
.under    btst #8,d0
          beq.s .end
          bset #3,d7
.end      tst.w d0
          bpl.s .out
          bset #0,d7
.out      rts

* d6 = the video half's interrupts, to events in d4
pictures  moveq #0,d4
          lea bits(pc),a0
.one      move.w (a0)+,d0
          beq.s .all
          move.w (a0)+,d1
          and.w d6,d0
          beq.s .one
          or.w d1,d4
          bra.s .one
.all      moveq #0,d5
          btst #1,d4
          bne.s .shown
* before the first picture the new values count from the field after the first data
          tst.b S_SHOWN(a2)
          bne.s .tell
          btst #11,d6
          beq.s .tell
          tst.b H_CLKON(a3)
          beq.s .tell
          bsr playmap
          bsr sequence
          bra.s .tell
.shown    st S_SHOWN(a2)
          tst.b H_DRAIN(a3)
          bne.s .field
          move.w #$072F,V_IER
.field    tst.b H_START(a3)
          bne.s .begun
          bsr ahead
.begun    clr.b H_BUSY(a3)
          moveq #0,d0
          move.w S_WAKE(a2),d0
          beq.s .seen
          clr.w S_WAKE(a2)
          moveq #1,d1
          os9 F_Send
.seen     move.l A_CLOCK,H_SEEN(a3)
          tst.b S_PLACE(a2)
          beq.s .size
          bsr place
.size     bsr newsize
          bsr hold
          move.w #EV_PIC+EV_GOP+EV_SOS+EV_LPD+EV_NIS,d5
* play from memory with all data gone: an event each field once the pictures stop (test title)
.tell     tst.b H_DRAIN(a3)
          beq.s .any
          btst #11,d6
          beq.s .any
          move.l A_CLOCK,d0
          sub.l H_SEEN(a3),d0
          cmpi.l #3000,d0
          blo.s .any
          cmpi.l #$1000000,d0
          bhs.s .any
          ori.w #EV_BUF,d4
* no next picture to wait for
          tst.b S_PLACE(a2)
          beq.s .any
          bsr place
.any      tst.w d4
          beq.s .out
          tst.b H_DRAIN(a3)
          beq.s .told
* from memory each field without data tells so
          andi.w #$FFFF-EV_BUF,H_STAT(a3)
.told     bsr report
          tst.b H_DRAIN(a3)
          beq.s .out
          btst #3,d6
          beq.s .out
          moveq #1,d3
          bsr endplay
.out      rts
bits      dc.w 4,EV_PIC,2,EV_GOP,1,EV_SOS,8,EV_LPD,$200,EV_EOS,$400,EV_EOI,$20,EV_BUF,0

* the chip showed the first picture by itself: the play starts with the next one
ahead     moveq #$0F,d0
          and.w V_PRPA,d0
          subq.w #1,d0
          cmpi.w #4,d0
          bhi.s .out
          add.w d0,d0
          move.w periods(pc,d0.w),d0
          add.l d0,H_PTS(a3)
.out      rts
* a picture's time at 22.5 kHz for 23.976, 24, 25, 29.97 and 30 pictures a second
periods   dc.w 938,938,900,751,750

* size, time code and number of the picture into the map; a new size is an event
newsize   bsr playmap
          moveq #0,d0
          move.w V_TCHM,d1
          move.w d1,d2
          lsr.w #6,d1
          andi.w #$1F,d1
          move.b d1,MD_TIMECD(a0)
          andi.w #$3F,d2
          move.b d2,MD_TIMECD+1(a0)
          move.w V_TCSP,d1
          move.w d1,d2
          lsr.w #6,d1
          andi.w #$3F,d1
          move.b d1,MD_TIMECD+2(a0)
          andi.w #$3F,d2
          move.b d2,MD_TIMECD+3(a0)
          move.w V_PICI,d1
          lsr.w #2,d1
          andi.w #$3FF,d1
          move.w d1,MD_TMPREF(a0)
* a0 = map: another picture size or rate than the map holds is an event in d4 (Green Book IX.8.2.3.1.25)
sequence  move.w V_SIZE,d0
          add.w d0,d0
          swap d0
          move.w V_SIZE+2,d0
          add.w d0,d0
          cmp.l MD_IMGSZ(a0),d0
          beq.s .rate
          move.l d0,MD_IMGSZ(a0)
          ori.w #EV_NIS,d4
.rate     move.w V_PRPA,d0
          andi.w #$0F,d0
          beq.s .out
          cmpi.w #5,d0
          bhi.s .out
          move.b rates-1(pc,d0.w),d0
          cmp.b MD_PICRT(a0),d0
          beq.s .out
          move.b d0,MD_PICRT(a0)
          ori.w #EV_NIS,d4
.out      rts
rates     dc.b 23,24,25,29,30,0

* slow motion waits after a picture, single pictures and scan until the title asks for more
hold      move.l H_SPEED(a3),d2
          cmpi.l #1,d2
          bls.s .out
          move.w #C_PAUSE,V_CMD
          subq.l #2,d2
          cmpi.l #6,d2
          bhi.s .out
          addq.w #1,d2
          mulu #1800,d2
          subi.l #900,d2
          add.l A_CLOCK,d2
          move.l d2,S_HOLD(a2)
          st S_HOLDON(a2)
.out      rts

* events d4 go into the title's block and, where asked for, out as a signal; d5 = bits of the last picture that go
report    move.w H_STAT(a3),d1
          move.w d4,d2
          move.w d1,d0
          tst.w H_AUD(a3)
          bne.s .fresh
          andi.w #EV_BUF,d0
          not.w d0
          and.w d0,d2
.fresh    not.w d5
          and.w d5,d1
          or.w d4,d1
          move.w d1,H_STAT(a3)
          move.l H_ASY(a3),d0
          beq.s .signal
          movea.l d0,a0
          tst.w H_AUD(a3)
          beq.s .shown
          andi.w #$18,d1
.shown    move.w (a0),d0
          andi.w #FAILED,d0
          or.w d0,d1
          move.w d1,(a0)
.signal   movea.l H_PD(a3),a0
          move.w PD_Signal(a0),d1
          move.w d1,d0
          andi.w #$07FF,d0
          tst.w H_AUD(a3)
          bne.s .mask
          bclr #0,d0
.mask     and.w d0,d2
          beq.s .out
          and.w d4,d0
          andi.w #$F800,d1
          or.w d0,d1
          bsr send
.out      rts

* the timer: one sector to the chip when its clock reference comes
feed      tst.b H_PLAY(a3)
          beq .out
          tst.b H_PAUS(a3)
          bne .out
          cmpi.w #-2,H_SYNC(a3)
          bne.s .run
          tst.b H_CLKON(a3)
          bne.s .run
* wait mode, until the other half names this path
          movea.l H_OTHER(a3),a4
          tst.b H_PLAY(a4)
          beq .out
          tst.w H_SYNC(a4)
          bmi .out
.run      tst.w H_AUD(a3)
          bne.s .buffer
          bsr first
.buffer   moveq #0,d5
          move.w #SECV,d5
          tst.w H_AUD(a3)
          beq.s .where
          move.w #SECA,d5
.where    move.l H_POS(a3),d0
          tst.l H_SIZE(a3)
          bne.s .memory
          tst.l d0
          beq .out
          movea.l d0,a5
          btst #0,(a5)
          beq .out
          movea.l 10(a5),a4
          bra.s .pack
.memory   suba.l a5,a5
          bsr playmap
          move.l H_SIZE(a3),d1
          move.l MD_ENLOOP(a0),d2
          tst.w MD_LPCNT(a0)
          beq.s .end
          cmp.l d2,d1
          bls.s .end
          move.l d2,d1
.end      sub.l H_POS(a3),d1
          bhi.s .left
          tst.w H_AUD(a3)
          bne.s .none
          tst.b H_DRAIN(a3)
          bne.s .none
* a start code after the last pack, so that the decoder knows its last picture is whole
          move.w #$0F2F,V_IER
          lea tail(pc),a4
          move.l a4,DMA1+$C
          move.w #TAILWORDS,DMA1+$A
          move.b #$30,DMA1+4
          move.b #$12,DMA1+5
          move.w #$0480,DMA1+6
          move.w #C_DMA,V_CMD
.none     st H_DRAIN(a3)
          rts
.left     cmp.l d5,d1
          bhs.s .whole
          move.l d1,d5
.whole    movea.l H_DATA(a3),a4
          adda.l H_POS(a3),a4
* a4 = the pack, d5 = its size, a5 = its play buffer or 0
.pack     tst.w H_AUD(a3)
          beq.s .check
          tst.b S_QUIET(a2)
          bpl.s .check
* no sound at another speed than normal, but its buffers go on; after it the sound starts anew
          tst.b S_VID+H_PLAY(a2)
          beq.s .anew
          tst.l S_VID+H_SPEED(a2)
          bne .free
.anew     clr.b S_QUIET(a2)
          clr.b H_CLKON(a3)
          move.w #A_STOP,A_CMD
          bsr playmap
          move.w MD_STREAM(a0),A_STREAM
          move.w #A_ARM,A_CMD
.check    cmpi.l #$1BA,(a4)
          bne.s .go
          move.b 4(a4),d0
          andi.b #$F0,d0
          cmpi.b #$20,d0
          bne.s .go
          lea 4(a4),a0
          bsr stamp
          move.l d0,d4
          bsr clock
          beq.s .begin
* scan takes the data as fast as it comes, until the picture is there
          tst.l H_SPEED(a3)
          bmi.s .go
          tst.b S_SIX(a2)
          bne.s .early
          tst.w H_AUD(a3)
          bne.s .due
.early    addi.l #LEAD,d0
.due      sub.l d4,d0
          btst #30,d0
          bne .out
          bra.s .go
.begin    bsr setclock
          tst.w H_AUD(a3)
          bne.s .check
          tst.l H_SIZE(a3)
          beq.s .check
          move.b #2,S_MORE(a2)
          bra.s .check
.go       tst.w H_AUD(a3)
          bne.s .copy
          tst.b H_HAVEPT(a3)
          bne.s .copy
          bsr firsttime
.copy     move.l a4,DMA1+$C
          move.w d5,d0
          lsr.w #1,d0
          move.w d0,DMA1+$A
          moveq #$30,d0
          tst.w H_AUD(a3)
          beq.s .mode
          moveq #$38,d0
.mode     move.b d0,DMA1+4
          move.b #$12,DMA1+5
          move.w #$0480,DMA1+6
          tst.w H_AUD(a3)
          bne.s .audio
          move.w #C_DMA,V_CMD
          andi.w #$FFFF-EV_BUF-EV_EOI-EV_EOS-EV_CNP,H_STAT(a3)
          bra.s .free
.audio    move.w #C_DMA,A_CMD
          andi.w #$FFF6,H_STAT(a3)
          clr.b S_QUIET(a2)
* the title's block says that sound plays from the first pack on, before the event for the first frame (Lost Eden waits for it 168 lines, 668 with the event)
          move.l H_ASY(a3),d0
          beq.s .free
          movea.l d0,a0
          move.w (a0),d0
          andi.w #FAILED,d0
          ori.w #$10,d0
          move.w d0,(a0)
* the signal goes in the middle of the time the original takes for a pack (Lost Eden's polling loop, phase of the signals in three games)
.free     move.l a5,d0
          bne.s .buffers
          move.w #MEMPACK,d0
          tst.w H_AUD(a3)
          beq.s .held
          moveq #MEMSOUND,d0
.held     dbra d0,.held
          bra .loop
.buffers  move.w #PACKWORK,d0
          move.w #PACKREST,-(sp)
          tst.w H_AUD(a3)
          beq.s .work
          moveq #SNDWORK,d0
          move.w #SNDREST,(sp)
.work     dbra d0,.work
          bsr.s .given
          move.w (sp)+,d0
.rest     dbra d0,.rest
          rts
* the play buffer is free again and its signal goes
.given    bclr #0,(a5)
          clr.l 24(a5)
          move.l 6(a5),d0
          move.l H_NEXT(a3),d4
          beq.s .chain
          move.l d4,d0
          clr.l H_NEXT(a3)
.chain    move.l d0,H_POS(a3)
          move.w 4(a5),d1
          beq.s .quiet
          bsr send
.quiet    tst.l d4
          beq.s .out
          moveq #EV_CNP,d4
          moveq #0,d5
          bsr report
.out      rts
.loop     add.l d5,H_POS(a3)
          bsr playmap
          move.l MD_ENLOOP(a0),d0
          beq.s .out
          cmp.l H_POS(a3),d0
          bhi.s .out
          tst.w MD_LCNTR(a0)
          beq.s .out
          subq.w #1,MD_LCNTR(a0)
          beq.s .out
          move.l MD_STLOOP(a0),H_POS(a3)
          clr.b H_CLKON(a3)
          rts

* a video packet without time stamps that holds an empty user data field (ISO 11172-1 and -2)
tail      dc.b 0,0,1,$E0,0,10,$0F,0,0,1,$B2,0,0,0,0,0
TAILWORDS equ 8

* a0 = the five bytes of a time stamp (ISO 11172-1); d0 = it in 22.5 kHz, 31 bits
stamp     moveq #0,d0
          move.b (a0)+,d0
          andi.w #$0E,d0
          moveq #27,d1
          lsl.l d1,d0
          moveq #0,d1
          move.b (a0)+,d1
          swap d1
          lsl.l #4,d1
          or.l d1,d0
          moveq #0,d1
          move.b (a0)+,d1
          lsr.w #1,d1
          swap d1
          lsr.l #3,d1
          or.l d1,d0
          moveq #0,d1
          move.b (a0)+,d1
          lsl.w #5,d1
          or.w d1,d0
          moveq #0,d1
          move.b (a0)+,d1
          lsr.w #3,d1
          or.w d1,d0
          rts

* d4 = the first clock reference of a3; close halves share one clock
setclock  movem.l d2-d3/a3-a4,-(sp)
          movea.l a3,a4
          movea.l H_OTHER(a3),a3
          bsr clock
          movea.l a4,a3
          beq.s .own
          move.l d0,d3
          move.l d0,d2
          sub.l d4,d2
          add.l d2,d2
          asr.l #1,d2
          bsr synced
          beq.s .loose
* data that lies ahead in a synchronised play waits for the clock (The 7th Guest, third film)
          tst.l d2
          bmi.s .joined
          cmpi.l #APART,d2
          bhs.s .own
          bra.s .joined
.loose    tst.l d2
          bpl.s .far
          neg.l d2
.far      cmpi.l #APART,d2
          bhs.s .own
          bra.s .share
.joined   movea.l a3,a4
          tst.w H_SYNC(a4)
          bpl.s .named
          movea.l H_OTHER(a3),a4
.named    move.l H_SOFF(a4),d0
          tst.w H_AUD(a3)
          beq.s .add
          neg.l d0
.add      add.l d0,d3
.share    bclr #31,d3
          bra.s .set
.own      move.l d4,d3
.set      move.l d3,H_SCR(a3)
          move.l A_CLOCK,H_AT(a3)
          st H_CLKON(a3)
          movem.l (sp)+,d2-d3/a3-a4
          rts

* the first presentation time in the video packets of the pack a4, d5 bytes
firsttime movem.l d2-d3/a4,-(sp)
          lea 0(a4,d5.w),a1
          lea 12(a4),a4
.packet   lea 24(a4),a0
          cmpa.l a1,a0
          bhs.s .none
* a packet may start at an odd address
          tst.b (a4)+
          bne.s .none
          tst.b (a4)+
          bne.s .none
          cmpi.b #1,(a4)+
          bne.s .none
          moveq #0,d3
          move.b (a4)+,d2
          move.b (a4)+,d3
          lsl.w #8,d3
          move.b (a4)+,d3
          cmpi.b #$E0,d2
          blo.s .skip
          cmpi.b #$EF,d2
          bls.s .video
.skip     adda.l d3,a4
          bra.s .packet
.video    cmpi.b #$FF,(a4)+
          beq.s .video
          subq.l #1,a4
          move.b (a4),d2
          andi.b #$C0,d2
          cmpi.b #$40,d2
          bne.s .time
          addq.l #2,a4
.time     move.b (a4),d2
          andi.b #$E0,d2
          cmpi.b #$20,d2
          bne.s .none
          movea.l a4,a0
          bsr stamp
          move.l d0,H_PTS(a3)
          st H_HAVEPT(a3)
.none     movem.l (sp)+,d2-d3/a4
          rts

* starts the pictures shortly before the first is due
first     tst.b H_START(a3)
          bne .out
          tst.b H_FRZ(a3)
          bne .out
          move.l H_SPEED(a3),d1
          bmi.s .asked
          tst.b H_HAVEPT(a3)
          beq.s .out
          tst.l d1
          beq.s .timed
          cmpi.l #SINGLE,d1
          bne.s .timed
* single pictures and scan start with an MV_Next (Green Book IX.8.2.3.1.18)
.asked    tst.b H_BUSY(a3)
          beq.s .out
          tst.l d1
          bpl.s .timed
          tst.b H_CLKON(a3)
          beq.s .out
* scan: as soon as the wanted time since the last picture is over, in 10 ms (figure IX.8.7)
          mulu #450,d1
          move.l A_CLOCK,d0
          sub.l H_SEEN(a3),d0
          cmp.l d1,d0
          blo.s .out
          bra.s .play
.timed    bsr clock
          beq.s .out
          move.w #STARTONE,d1
          cmpi.w #-1,H_SYNC(a3)
          beq.s .lead
          moveq #$0F,d1
          and.w V_PRPA,d1
          subq.w #3,d1
          beq.s .pal
          move.w #STARTFAST-STARTSYNC,d1
.pal      addi.w #STARTSYNC,d1
.lead     andi.l #$FFFF,d1
          add.l d1,d0
          sub.l H_PTS(a3),d0
          btst #30,d0
          bne.s .out
.play     bsr.s startnow
.out      rts

* slow motion slows the clock from here on
startnow  bsr clock
          beq.s .go
          move.l d0,H_SCR(a3)
          move.l A_CLOCK,H_AT(a3)
.go       st H_START(a3)
          move.w #C_PLAY,V_CMD
          rts
