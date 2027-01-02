* OS-9 (Technical Manual): system calls, path descriptor, device table, module header
F_Fork    equ 3
F_Wait    equ 4
F_Chain   equ 5
F_Exit    equ 6
F_Send    equ 8
F_Icpt    equ 9
F_Sleep   equ $0A
F_PrsNam  equ $10
F_RTE     equ $1E
F_Link    equ $00
F_UnLink  equ $02
F_DatMod  equ $25
F_SRqMem  equ $28
F_SRtMem  equ $29
F_IRQ     equ $2A
I_Open    equ $84
I_Read    equ $89
I_GetStt  equ $8D
I_Close   equ $8F
E_PERMIT  equ $A4
E_BPNUM   equ $C9
E_BMODE   equ $CB
E_MEMFUL  equ $CF
E_UNKSVC  equ $D0
E_DEVBSY  equ $FA
E_ILLPRM  equ $600
E_UNID    equ $604
E_NOPLAY  equ $609
E_ABORT   equ $60A
M_EXEC    equ $30
M_TYP     equ 75
PD_PD     equ 0
PD_DEV    equ 4
PD_COUNT  equ 26
PD_Signal equ 42
PD_TYP    equ 131
V_DRIV    equ 0
V_STAT    equ 4
* caller's registers behind a5
R_D0      equ 0
R_D1      equ 4
R_D2      equ 8
R_D3      equ 12
R_D4      equ 16
R_D5      equ 20
R_D6      equ 24
R_D7      equ 28
R_A0      equ 32
R_A1      equ 36
R_A4      equ 48
* calls from our file manager to our driver besides the title's own
X_OPEN    equ $7F01
X_CLOSE   equ $7F02
* lines the original's programs and opens take longer than ours (call logs of both boards), and turns of an empty loop in a line
PERLINE   equ 43
W_CONFIG  equ 4904-IMPEG*512
W_CHECK   equ 765-IMPEG*14
* so much less on a player with 262 lines
W_NTSC    equ 12
W_VIDEO   equ 379-IMPEG*13
* the path that is opened first takes longer: the original makes a data module for both then
W_FIRST   equ -87+IMPEG*16
W_AUDIO   equ 94-IMPEG*2
W_CLOSE   equ 25
W_PLAY    equ 8
W_HELD    equ 3
W_SYNC    equ 6
W_GO      equ 2
W_RELEASE equ 8
W_SHOW    equ 14
W_PAUSE   equ 9
W_MOVE    equ 9
* in the storage both devices share: a path was opened
S_MADE    equ $3B
