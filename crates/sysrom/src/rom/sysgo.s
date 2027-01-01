* First program of a player with this cartridge: the calls of the player's own one (seen in call logs), and the picture memory as an area of its own.
* the kernel's circular list of memory areas, from the longword at address 0
AREAS     equ $3FC
A_NEXT    equ 8
A_PREV    equ 12
A_FREE    equ 16
A_ZERO    equ 24
A_START   equ 28
A_SIZE    equ 32
A_KIND    equ 36
A_COLOUR  equ 38
* stays 0: only a request for this colour gets the area
A_PRIOR   equ 40
NODE      equ 42
PICMEM    equ $E80000
PICSIZE   equ $80000
V_BORDER  equ $E04066

start     lea signal(pc),a0
          os9 F_Icpt
          lea config(pc),a0
          bsr run
          move.w #W_CONFIG,d0
          bsr pause
          bsr picture
* the pointing device's processor is asked for item 7 before the shell starts
.shell    lea slave(pc),a0
          moveq #3,d0
          os9 I_Open
          bcs.s .play
          move.w d0,d5
          moveq #$5C,d1
          moveq #7,d2
          os9 I_GetStt
          move.w d5,d0
          os9 I_Close
.play     lea play(pc),a0
          bsr run
          bcs .fail
          tst.w d1
          beq.s .shell
* the status file tells a 525-line player by LI="525"
          move.w #W_CHECK,d6
          lea status(pc),a0
          moveq #1,d0
          os9 I_Open
          bcs.s .wait
          move.w d0,d5
* free picture memory as the buffer: the stack is as small as the original's, which puts a title's memory at the same address
          lea PICMEM+$1000,a0
          movea.l a0,a4
          moveq #124,d1
          os9 I_Read
          move.w d5,d0
          os9 I_Close
          movea.l a4,a0
          moveq #120,d1
.look     cmpi.b #$35,(a0)+
          bne.s .next
          cmpi.b #$32,(a0)
          beq.s .short
.next     dbra d1,.look
          bra.s .wait
.short    subi.w #W_NTSC,d6
.wait     move.w d6,d0
          bsr pause
          lea launcher(pc),a0
          lea title(pc),a1
          moveq #3,d2
          bsr regs
          os9 F_Chain
.fail     os9 F_Exit

signal    os9 F_RTE

* spends d0 display lines, so that a title starts as long after a click as with the player's own programs
pause     move.w #PERLINE,d1
.one      dbra d1,.one
          dbra d0,pause
          rts

* runs the program a0 to its end; d1 = its status
run       lea plain(pc),a1
          moveq #1,d2
          bsr regs
          os9 F_Fork
          bcs.s .out
          os9 F_Wait
.out      rts

regs      moveq #0,d0
          moveq #0,d1
          moveq #3,d3
          moveq #0,d4
          rts

* the entry is cut from the first free block of plane A that is large enough, where the original has it
picture   lea V_BORDER,a0
          moveq #63,d0
.wake     clr.w (a0)
          dbra d0,.wake
          suba.l a3,a3
          movea.l (a3),a3
          lea AREAS(a3),a3
          lea PICMEM,a0
          move.l a3,(a0)
          cmpa.l (a0),a3
          bne .out
          movea.l a3,a4
.area     movea.l A_NEXT(a4),a4
          cmpa.l a3,a4
          beq .out
          cmpi.w #$80,A_COLOUR(a4)
          bne.s .area
          lea A_FREE(a4),a4
          movea.l a4,a1
.block    movea.l (a1),a1
          cmpa.l a4,a1
          beq .out
          cmpi.l #$3A,8(a1)
          bcs.s .block
* the rest of the block takes its place in the list
          lea NODE(a1),a2
          movea.l (a1),a0
          move.l a0,(a2)
          move.l a2,4(a0)
          movea.l 4(a1),a0
          move.l a0,4(a2)
          move.l a2,(a0)
          move.l 8(a1),d0
          subi.l #NODE,d0
          move.l d0,8(a2)
          lea PICMEM,a0
          lea A_FREE(a1),a2
          move.l a2,(a0)
          move.l a2,4(a0)
          move.l #PICSIZE,8(a0)
          move.l a0,(a1)
          move.l #PICMEM+PICSIZE,4(a1)
          move.l a0,A_FREE(a1)
          move.l a0,A_FREE+4(a1)
          clr.l A_ZERO(a1)
          move.l a0,A_START(a1)
          move.l #PICSIZE,A_SIZE(a1)
          move.w #1,A_KIND(a1)
          move.w #$90,A_COLOUR(a1)
          clr.w A_PRIOR(a1)
          movea.l A_NEXT(a3),a4
          move.l a4,A_NEXT(a1)
          move.l a3,A_PREV(a1)
          move.l a1,A_PREV(a4)
          move.l a1,A_NEXT(a3)
.out      rts

config    dc.b "config",0
status    dc.b "/nvr/csd",0
play      dc.b "play",0
launcher  dc.b "launcher",0
slave     dc.b "/slave",0
plain     dc.b 13
title     dc.b "-c",13
