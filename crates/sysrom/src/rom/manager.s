* File manager for the full motion devices: hands each call to the driver, which holds the state of both decoders.
table     dc.w unk-table,open-table,unk-table,unk-table,unk-table,unk-table
          dc.w unk-table,unk-table,unk-table,unk-table,getstat-table,setstat-table,close-table

unk       move.w #E_UNKSVC,d1
          ori #1,ccr
          rts

* the name ends the path; the caller's a0 moves past it
open      movem.l d2/a1-a6,-(sp)
          movea.l R_A0(a5),a0
          os9 F_PrsNam
          bcs.s .out
          move.l a1,R_A0(a5)
          movem.l (sp),d2/a1-a6
          move.w #W_VIDEO,d0
          tst.b PD_TYP(a1)
          beq.s .wait
          move.w #W_AUDIO,d0
.wait     movea.l PD_DEV(a1),a0
          movea.l V_STAT(a0),a0
          tst.b S_MADE(a0)
          bne.s .line
          st S_MADE(a0)
          addi.w #W_FIRST,d0
.line     move.w #PERLINE,d1
.one      dbra d1,.one
          dbra d0,.line
          move.w #X_OPEN,d0
          bsr.s driver
.out      movem.l (sp)+,d2/a1-a6
          rts

* the kernel calls this for each path that goes; the last one counts
close     tst.w PD_COUNT(a1)
          beq.s .last
          moveq #0,d1
          rts
.last     move.w #X_CLOSE,d0
          bra.s setcode

getstat   move.w R_D1+2(a5),d0
          movem.l d2/a1-a6,-(sp)
          moveq #6,d2
          bsr.s enter
          movem.l (sp)+,d2/a1-a6
          rts

setstat   move.w R_D1+2(a5),d0
setcode   movem.l d2/a1-a6,-(sp)
          bsr.s driver
          movem.l (sp)+,d2/a1-a6
          rts

driver    moveq #8,d2
* d2 = offset of the entry in the driver's table
enter     movea.l PD_DEV(a1),a0
          movea.l V_STAT(a0),a2
          movea.l V_DRIV(a0),a3
          move.l M_EXEC(a3),d1
          add.w d2,d1
          move.w 0(a3,d1.l),d1
          jmp 0(a3,d1.w)
