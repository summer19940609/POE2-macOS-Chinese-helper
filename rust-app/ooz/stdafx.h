#pragma once
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <assert.h>
#include <stdint.h>
typedef unsigned char byte;
typedef unsigned char uint8;
typedef unsigned int uint32;
typedef uint64_t uint64;
typedef int64_t int64;
typedef signed int int32;
typedef unsigned short uint16;
typedef signed short int16;
typedef unsigned int uint;
#define __forceinline inline __attribute__((always_inline))
static inline unsigned char _BitScanReverse(unsigned long *i, uint32 x){ *i = 31 - __builtin_clz(x); return x!=0; }
static inline unsigned char _BitScanForward(unsigned long *i, uint32 x){ *i = __builtin_ctz(x); return x!=0; }
static inline uint32 _rotl(uint32 v, int n){ n&=31; return n? (v<<n)|(v>>(32-n)) : v; }
#define _byteswap_ushort(x) __builtin_bswap16(x)
#define _byteswap_ulong(x) __builtin_bswap32(x)
#define _byteswap_uint64(x) __builtin_bswap64(x)
/* ---- portable scalar emulation of the SSE2 intrinsics ooz uses ---- */
typedef struct { uint8_t b[16]; } __m128i;
typedef __m128i __m128;
typedef uint64_t __m64;
#define _MM_HINT_T0 0
#define _mm_prefetch(p, h) ((void)(p))
static inline __m128i _mm_loadu_si128(const __m128i *p){ __m128i r; memcpy(&r,p,16); return r; }
static inline void _mm_storeu_si128(__m128i *p, __m128i a){ memcpy(p,&a,16); }
static inline __m128i _mm_loadl_epi64(const __m128i *p){ __m128i r; memset(&r,0,16); memcpy(&r,p,8); return r; }
static inline void _mm_storel_epi64(__m128i *p, __m128i a){ memcpy(p,&a,8); }
static inline void _mm_storeh_pi(__m64 *p, __m128 a){ memcpy(p,a.b+8,8); }
static inline __m128 _mm_castsi128_ps(__m128i a){ return a; }
static inline __m128i _mm_set1_epi8(char v){ __m128i r; memset(r.b,(uint8_t)v,16); return r; }
static inline __m128i _mm_set1_epi32(int v){ __m128i r; for(int i=0;i<4;i++) memcpy(r.b+4*i,&v,4); return r; }
static inline __m128i _mm_add_epi8(__m128i a, __m128i b){ for(int i=0;i<16;i++) a.b[i]+=b.b[i]; return a; }
static inline __m128i _mm_sub_epi8(__m128i a, __m128i b){ for(int i=0;i<16;i++) a.b[i]-=b.b[i]; return a; }
static inline __m128i _mm_and_si128(__m128i a, __m128i b){ for(int i=0;i<16;i++) a.b[i]&=b.b[i]; return a; }
static inline __m128i _mm_xor_si128(__m128i a, __m128i b){ for(int i=0;i<16;i++) a.b[i]^=b.b[i]; return a; }
static inline __m128i _mm_max_epu8(__m128i a, __m128i b){ for(int i=0;i<16;i++) if(b.b[i]>a.b[i]) a.b[i]=b.b[i]; return a; }
static inline __m128i _mm_cmpeq_epi8(__m128i a, __m128i b){ for(int i=0;i<16;i++) a.b[i]=(a.b[i]==b.b[i])?0xff:0; return a; }
static inline int _mm_movemask_epi8(__m128i a){ int m=0; for(int i=0;i<16;i++) m|=((a.b[i]>>7)&1)<<i; return m; }
static inline __m128i _mm_shuffle_epi32(__m128i a, int imm){ __m128i r; for(int i=0;i<4;i++) memcpy(r.b+4*i,a.b+4*((imm>>(2*i))&3),4); return r; }
static inline __m128i _mm_slli_si128(__m128i a, int n){ __m128i r; for(int i=0;i<16;i++) r.b[i]= i>=n ? a.b[i-n] : 0; return r; }
static inline __m128i _mm_srli_epi16(__m128i a, int n){ for(int i=0;i<8;i++){ uint16_t v; memcpy(&v,a.b+2*i,2); v>>=n; memcpy(a.b+2*i,&v,2);} return a; }
static inline __m128i _mm_unpacklo_epi8(__m128i a, __m128i b){ __m128i r; for(int i=0;i<8;i++){ r.b[2*i]=a.b[i]; r.b[2*i+1]=b.b[i]; } return r; }
static inline __m128i _mm_unpackhi_epi8(__m128i a, __m128i b){ __m128i r; for(int i=0;i<8;i++){ r.b[2*i]=a.b[8+i]; r.b[2*i+1]=b.b[8+i]; } return r; }
