#include "stdafx.h"
struct LznaState; struct BitknitState;
int LZNA_DecodeQuantum(byte *dst, byte *dst_end, byte *dst_start, const byte *src, const byte *src_end, struct LznaState *lut) { return -1; }
size_t Bitknit_Decode(const byte *src, const byte *src_end, byte *dst, byte *dst_end, byte *dst_start, BitknitState *bk) { return 0; }
void LZNA_InitLookup(LznaState *lut) {}
void BitknitState_Init(BitknitState *bk) {}
extern int Kraken_Decompress(const byte *src, size_t src_len, byte *dst, size_t dst_len);
extern "C" int ooz_decompress(const byte *src, size_t src_len, byte *dst, size_t dst_len) { return Kraken_Decompress(src, src_len, dst, dst_len); }
