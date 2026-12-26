#!/usr/bin/env python3
"""POE2 minimap personal marker (MyPlayer) recolor: orange X -> bright gold.

Edits only the BC7 blocks of the MyPlayer icon in art/2dart/minimap/player.dds.
MyPlayer is row 0 of data/balance/minimapicons.datc64, which is atlas cell 0
(top-left 64x64). Only endpoint colour bits are changed, so the shape, outline
and alpha stay exactly as in the original, and indices are untouched.
Mip levels 0-4 are changed; smaller mips share 4x4 blocks with neighbouring
icons and are left alone.

The texture lives in Bundles2/Streaming/Folders/art/2dart/minimap.bundle.bin.
The host bundle is backed up to <game>/.poe2-marker-gold/ before writing.
Does NOT touch Bundles2/_.index.bin.

Usage:
  python3 patch_marker_gold.py status  <game_dir>
  python3 patch_marker_gold.py apply   <game_dir>
  python3 patch_marker_gold.py restore <game_dir>

Prints one JSON object to stdout.
"""
from __future__ import annotations

import hashlib
import json
import os
import struct
import sys
import time
from collections import OrderedDict

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import poeidx
import poeget

PATH = "art/2dart/minimap/player.dds"
BAK_DIR_NAME = ".poe2-marker-gold"
MANIFEST = "manifest.json"

ORIG_SHA256 = "6eb25241340f96acbac8426a154b66843e6f8ed9adc78431be1d00a680d05798"
GOLD_SHA256 = "160adab62c46dc83be2e1b3e96bd288e2cd0d511da6d9d37307776193e8e69a3"

# (offset within player.dds, original block hex, gold block hex)
BLOCKS = [
    (7364, '90e3070704e10320f9f90100244006ec', '90e3870d04e10320f9f90100244006ec'),
    (7380, '90e2870784f1030c5e7e01900454722f', '90e2870d84f1030c5e7e01900454722f'),
    (7396, 'c0800710010000280000120026017f13', 'c0400900020000280000120026017f13'),
    (7492, 'c08007100100002800000021105342f9', 'c04009000200002800000021105342f9'),
    (7508, '10a1850280f003002ada00000099d05f', '1001060780f003002ada00000099d05f'),
    (10932, 'c080071001000028002001204543efab', 'c040090002000028002001204543efab'),
    (10948, '90c30b0808f2fbf1e9c9418e80081205', '90e38b0d08f2fbf1e9c9418e80081205'),
    (10964, 'b0ff7365c2ff010100041eaf880ad200', 'b0ff6f68c2ff010100041eaf880ad200'),
    (10980, '90e4070ac69ff0a1810008c024aff27b', '90e4870dc69ff0a1810008c024aff27b'),
    (11060, '800b30eb804108000000f39b8028733d', '800b30ee80c108000000f39b8028733d'),
    (11076, '804a491f8f8111000490ff7fc373bf0c', '804a59df0fb535000490ff7fc373bf0c'),
    (11092, '8000fe0a194b081800fcffdf8995171f', '8080ff4de9bd101800fcffdf8995171f'),
    (11108, '10028604c8f003020a3e0090007df00f', '10820609caf003020a3e0090007df00f'),
    (14500, '1082850242f1ab892920d08ffdc80ff0', '10e2850642f1ab892920d08ffdc80ff0'),
    (14516, '80cde17f8c66030825f4ffbf037e0f3e', '80cdf97f0cbd030825f4ffbf037e0f3e'),
    (14532, '90e80b0ccaf6afffffff89a000b7fbff', '90eaa30dcaf6afffffff89a000b7fbff'),
    (14548, '16e8ffff587dfec262307f1bb4c7aa14', '16f2ffffeb6ddfc262307f1bb4c7aa14'),
    (14564, 'c0ffbf5eba20feff41f963b98798a9cb', 'c0ffffddbe20feff41f963b98798a9cb'),
    (14580, '90ffb021c0ffc0810000fe0ff5400a00', '903fed23c0ffc0810000fe0ff5400a00'),
    (14596, '1041060482e003022aae0090005df033', '10c1860982e003022aae0090005df033'),
    (14612, 'c08007100100002800000021226366f9', 'c04009000200002800000021226366f9'),
    (14628, '90e38b06c4f10320f1fd0102244998f9', '90e38b0dc4f10320f1fd0102244998f9'),
    (14644, '804c89df0b23150023e0ffbf6b1d0cb4', '804ca9ff0bb9350023e0ffbf6b1d0cb4'),
    (14660, 'c0ff5fd95f58feff97dcc4fe53fd52d8', 'c0ffbffd5e58feff97dcc4fe53fd52d8'),
    (14676, '12bf1cf63b26c1c91084211f59911d38', '12ff9ffeb73dee091188211f59911d38'),
    (14692, '903f7172810fe1c90000facfffff6b0a', '907f7975810fe1c90000facfffff6b0a'),
    (14724, 'c0800710010000281a00170014001300', 'c0400900020000281a00170014001300'),
    (18084, '8014100581300800000051369c34d040', '8014104581301000000051369c34d040'),
    (18100, '10c30505c46f800328a0004000aff07b', '10238607c46f800328a0004000aff07b'),
    (18116, '563f283cba152c0e121405e0031823e4', '563f2a4c3719448e121805e0031823e4'),
    (18132, 'c0ffbf5eba20feff41995297779687b9', 'c0ffffddbe20feff41995297779687b9'),
    (18148, 'c03f7fb87a28feff79a654a5707799ad', 'c0ffdfdd7e28feff79a654a5707799ad'),
    (18164, '60ffffadd558e4a3d3ea5bdf0150a5ea', '60ffbfbbdd60e4a3d3ea5bdf0150a5ea'),
    (18180, '901d2922c03f80000000880f80009000', '905f6d24c03f80000000880f80009000'),
    (18196, '90a50f0504f5a3f5ffff4b90e8e4ffdf', '90e58f0d04f5a3f5ffff4b90e8e4ffdf'),
    (18212, 'c4a1f79f77b3d6430c08318468af2f95', 'c4e9ffffffb8f7de1b08318468af2f95'),
    (18228, 'c07ffe675220feff390246838b789e67', 'c0ffbfdd5620feff390246838b789e67'),
    (18244, 'c0ff1f274e40feff97fc506620972055', 'c0ffbfed4e40feff97fc506620972055'),
    (18260, '2ebffec33ada7bc9d117837d0899ce17', '2efffff3f7ddd309d21b837d0899ce17'),
    (18276, '8087fd05c13f0afa60fc5ffef2db6f31', '8007ff45e53f92fa80fc5ffef2db6f31'),
    (21700, '10479000804ff08517de06e00abff5df', '10499c00804ff08517de06e00abff5df'),
    (21716, '90a20717c88f01000004fc8ff4009800', '90e2871dc88f01000004fc8ff4009800'),
    (21732, '5afdbe0bd2a609c5910c839e6de1dadc', '5affff0bf67d0bc5a10c839e6de1dadc'),
    (21748, '60ffbf2d0559b84f5febcba155a4e5e5', '60ffbfdb1d69b84f5febcba155a4e5e5'),
    (21764, '60ff3f69a55868033737328b005465ba', '60ff7ffbbc7068033737328b005465ba'),
    (21780, '60ff3f69a5586803ffd4fc04004185be', '60ff7ffbbc706803ffd4fc04004185be'),
    (21796, '60ff7f6885504097f7e1fdfdfbe0a4e4', '60ff7fbbad584097f7e1fdfdfbe0a4e4'),
    (21812, 'b0ffa72746decb53292102b62ae3366d', 'b0ffef2d46decb53292102b62ae3366d'),
    (21828, 'e773debf28bc34001a6a453240639f77', 'e777febf35bc3b001a6a453240639f77'),
    (21844, '80c6f404ad2f8af940fc3ffeda6f310c', '8006f644d52f12fa60fc3ffeda6f310c'),
    (21860, '80c931800c02040000d80348f8360c02', '804932801c02040000d80348f8360c02'),
    (25300, '10628502c0f0d7c8c9d35b8fa8881af5', '10c20506c0f0d7c8c9d35b8fa8881af5'),
    (25316, '01dcfd15aaf006224620a55c86f26c48', '01feff1bbabb17224620a55c86f26c48'),
    (25332, '0ef27dbb51963d06921409ced9eefd91', '0effffe7f67dcb47a21809ced9eefd91'),
    (25348, '60ffff8ae35014634655fd4951a5fdb4', '60ffff5a1a6114634655fd4951a5fdb4'),
    (25364, 'c0f06f94512cfeff46148606ae79a99c', 'c0fc335d6438feff46148606ae79a99c'),
    (25380, '60ffffe9a34040e726124df5034a6bbf', '60ff7f7bcc5040e726124df5034a6bbf'),
    (25396, 'e4b5dfbecb74139f4840a1d500e02101', 'e4fffffedbdd37e75440a11701e02101'),
    (25412, '901f79c2c1bf80c8f3c9d9dffff7dfff', '905f79c4c1bf80c8f3c9d9dffff7dfff'),
    (25428, 'c0c02850010802254e12140002001300', 'c0002b50020802254e12140002001300'),
    (28852, 'c08007100100002800000021105342f9', 'c04009000200002800000021105342f9'),
    (28868, '90c38b05c6e10320f1fd0102244916f9', '90e38b0dc6e10320f1fd0102244916f9'),
    (28884, '90c3870648f9fbffffff0b2fffffffff', '90e3870d48f9fbffffff0b2fffffffff'),
    (28900, '403d1b878a38feff318654b796ee73cb', 'c0ffdfed8e40feff318654b796ee73cb'),
    (28916, 'c0b797268a30feff4076f7ac98ad25a6', 'c07ffd6d9e3cfeff4076f7ac98ad25a6'),
    (28932, 'c02f33057a34feff318654b796ee73cb', 'c0fb173d9d40feff318654b796ee73cb'),
    (28948, '402baf847128feff9bc9ea9c957a1154', 'c0f5d21b8c30feff9bc9ea9c957a1154'),
    (28964, 'c0ea3ab45a2cfeff85abb6dab2adb3ab', '40f59feb7634feff85abb6dab2adb3ab'),
    (28980, '60ff7f09865858af2f83153ce4d09498', '60ff7fbb9d6058af2f83153ce4d09498'),
    (28996, '907e3021c22f82010000880da4000200', '907f6c21c22f82010000880da4000200'),
    (29012, '90a0830686f1030436fe0a2005947247', '90e0830d86f1030436fe0a2005947247'),
    (32420, '800b30ea804108000000f3158028733d', '800b30ec80b108000000f3158028733d'),
    (32436, '804a41df8e811100068cff3fc1733f0c', '804a517f0fb42f00068cff3fc1733f0c'),
    (32452, '3ae9ffffd029fac2924cf27f9bcacd55', '3af3ffffec7de3c2924cf27f9bcacd55'),
    (32468, '40fe7f479d64feff29124c119f03ad57', 'c0fffffd9e64feff29124c119f03ad57'),
    (32484, 'c07ddba7a23cfeff85f912a532666244', 'c0ffffeda644feff85f912a532666244'),
    (32500, '0ef27dbb51963d069214a914a8ffed00', '0effffe7f67dcb47a218a914a8ffed00'),
    (32516, '2ea6eee84e6790c5013c9844839b3f2f', '2eefeffce96de00602409844839b3f2f'),
    (32532, '9036a830c23f030000060c8002bc43ff', '903be040c23f030000060c8002bc43ff'),
    (32548, '40378f95612cfe7f4902331223111f01', 'c0ffd22d7438fe7f4902331223111f01'),
    (32564, 'c0f63d355b2cfe7f70e491e6b1fbc2fe', 'c0ffdfed6e30fe7f70e491e6b1fbc2fe'),
    (32580, '60ffff0ba858bcfb4bab8b8ae4e4e9f9', '60ff7fbbad58bcfb4bab8b8ae4e4e9f9'),
    (32596, '52ffff339b0c16448208838c2c1a19d6', '52ffff33f67d17448208838c2c1a19d6'),
    (32612, '8055225f1251150005fdf17ffdcf9910', '80d522df2ab12b0045fdf17ffdcf9910'),
    (32628, '801618250131080000805134000c1872', '801618650131140000805134000c1872'),
    (36004, '8089399f12a10f0028a8ffbfff16040e', '8089493f93b32d0028a8ffbfff16040e'),
    (36020, 'f3ffbf9cdf9f9a862ae8452c444aca1d', 'f3ffdfbebbbb9a862ae8452c444aca1d'),
    (36036, 'fbe7fbffc5d9918282a4073c1093ec86', 'fbe7ffbfa5bb9b8282a4073c1093ec86'),
    (36052, 'c0ffdff79d70feff2b542453aa14bf38', 'c0ffff0d9f70feff2b542453aa14bf38'),
    (36068, '22ff8eee2286790b2228fe3b6b235de8', '22ff2ffff7bdde0b222cfe3b6b235de8'),
    (36084, '90be3c41c04f020000808b8425830ede', '90bf6c41c04f020000808b8425830ede'),
    (36100, '808c3f03cd21c80100fc1faaf0df0e02', '80cc4f43f123d00100fc1faaf0df0e02'),
    (36116, '102a940080f0cbadde7ee59fac400400', '102cac0080f0cbadde7ee59fac400400'),
    (36132, '90e20706c8af0000020e500da4019000', '90e2870dc8af0000020e500da4019000'),
    (36148, '8cb6ff3b86c51e3a618c214668b578c7', '8cfeffbf86bdf79e618c214868b578c7'),
    (36164, 'c0fe5f565434feff05a324f395eaa3e8', 'c0ffbfed5634feff05a324f395eaa3e8'),
    (36180, 'c0ff7fd86764fe7f41b733e954fb95fe', 'c0ffdffd6664fe7f41b733e954fb95fe'),
    (36196, 'ffdfffdf99f55d6463e4d78fe95b1831', 'ffffffbfdbbb5b8463e4d78fe95b1831'),
    (36212, '90e78f0bd2bfe8210100047002b7f1bb', '90e91f0ed2bfe8210100047002b7f1bb'),
    (36228, '8016304681310a004000133f060c1813', '801630a6813116006000133f060c1813'),
    (39588, '90618103c48f00000256fd17004ba46d', '90c10106c48f00000256fd17004ba46d'),
    (39604, '90800103c0ff0000a85e008044a2cf9e', '90e08106c0ff0000a85e008044a2cf9e'),
    (39620, '9bfcfd5f72f91b8482c6d734deb6e5f3', 'bbfeff9fbabb1b8482c6d734deb6e5f3'),
    (39636, 'e77ff95f9fd4560844e6cd7cf1bcaad6', 'e7dfffbf9bbb5b0846e6cd7cf1bcaad6'),
    (39652, '800b37053d31c80000fc5ff008a4713f', '80cb37456d31d00000fc5ff008a4713f'),
    (39668, '800632800c02040000780348c8fb360c', '808632802402040000780348c8fb360c'),
    (39716, '80140187084002000010807ee50b6fbf', '80140189087002000010807ee50b6fbf'),
    (39732, '90e20706c8af00020e5e401a00098004', '90e2870dc8af00020e5e401a00098004'),
    (39748, 'fcfffe3fc066210e689451c000afe8d0', 'fcffff3fd0bdf70e7298510001afe8d0'),
    (39764, '8cfefffdffeafdee9c10534c121afcb1', '8cfeffffffbdf7de9c10534c121afcb1'),
    (39780, 'f15f5fe33bf9424422202fb924d3576f', 'f19fbfa37b7b434422202fb924d3576f'),
    (39796, '90173c20c03f010000c8679dffab8db2', '901d6420c03f010000c8679dffab8db2'),
    (43188, '8043411e0d1205000494fabf6369581a', '8043515f8db413000494fabf6369581a'),
    (43204, 'e1ff511add274e660062b7689dc7ba26', 'e1ff55bedb335a660062b7689dc7ba26'),
    (43220, '90993431c09f0000c9fbc51edeb66fff', '909f6c41c09f0000c9fbc51edeb66fff'),
    (43236, '800932600c020400007403067c3f0c02', '8089326020020400007403067c3f0c02'),
    (43316, 'c08007100100002832f7106200210000', 'c04009000200002832f7106200210000'),
    (43332, '10271000c02f70c10d37046001f7f09b', '10291c00c02f70c10d37046001f7f09b'),
    (43348, '903f6850c08f020000040672027fe3df', '903f6c50c08f020000040672027fe3df'),
    (43364, '905f5040c0df02004081ed2ffb582db0', '905f6c40c0df02004081ed2ffb582db0'),
    (43380, '10020502c02fb8283216000ce0985fff', '10420504c02fb8283216000ce0985fff'),
    (46772, '90250b0706f8ffffff7fe88ddd388100', '90e58b0d08f8ffffff7fe88ddd388100'),
    (46788, '1053a820804f68d5f5fd0106d5f2efff', '1058d020804f68d5f5fd0106d5f2efff'),
    (46804, 'c0c02850010802253e01130001000000', 'c0002b50020802253e01130001000000'),
    (46932, '10271000c0e0c30d375eeb8ff0400620', '10291c00c0e0c30d375eeb8ff0400620'),
    (46948, '90820706c4ff0000020ee005c8019000', '90e2870dc4ff0000020ee005c8019000'),
    (46964, '10271000c02fc8c9c9cff70ffe800ff4', '10291c00c02fc8c9c9cff70ffe800ff4'),
    (5162900, '10408103043003000080000000000060', '10808105043003000080000000000060'),
    (5162916, '1040820442f083a0a1ab0004f400afe8', '10c0820942f083a0a1ab0004f400afe8'),
    (5162932, '8055805f03b419082504ff3f07367ad1', '8055a0ff83b835082504ff3f07367ad1'),
    (5162948, '80160822011006000080203000000012', '80160862011014000080203000000012'),
    (5162980, '8008483f815201000300fb790180403b', '8008587f01b515000300fb790180403b'),
    (5162996, '8012409f81410b002280fbfb03161e7c', '801250ff81b41b002280fbfb03161e7c'),
    (5164692, '1020010240f0a3a10001800ec4000400', '1060010540f0a3a10001800ec4000400'),
    (5164708, '909fe05080df2000000e66dd0077705f', '909fec5080df2000000e66dd0077705f'),
    (5164724, 'ddffff7ffdd8562424c4e76796ae600b', 'fdffffbfbbbb5b2424c4e76796ae600b'),
    (5164740, '80516723ad22880000fc3d6c1c708000', '80d17f63ed26940000fc3d6c1c708000'),
    (5164756, '808a481d06b20c000284fa3b02e91e02', '808a589f06b523000284fa3b02e91e02'),
    (5164772, 'b0ff130ecae4ffffffff9b3ff61bab8d', 'b0ffab0dcae4ffffffff9b3ff61bab8d'),
    (5164788, 'f07e64f0e7712308c151c88c300010c8', 'f0ff6ffde7712308c151c88c300010c8'),
    (5164804, '8089e241110d0ec8a0ec1fb0081e0e00', '8009e3812d0d18c8c0ec1fb0081e0e00'),
    (5166516, '90a50f06c8ff00000e0efe8ff8c80ef5', '90e58f0dc8ff00000e0efe8ff8c80ef5'),
    (5166532, '5e7b6bea5ae458875114e73623c9493d', '5e3f0eff779cdac76114e73623c9493d'),
    (5166548, 'c07732b54928feff110344028a45ee78', 'c0ffb6fd5430feff110344028a45ee78'),
    (5166564, '8008cf852d3c8cb820fc8f7200c05161', '80c8cfe56d3c9ab820fc8f7200c05161'),
    (5166580, '80c956e0e403083600fc0c58f0160200', '80c966e06406083e00fc0c58f0160200'),
    (5168276, '803240e00002080000000b10000040e0', '803250e00004080000000b10000040e0'),
    (5168292, '804a487f067211002684fa3d03e93d04', '804a581f07b529002684fa3d03e93d04'),
    (5168308, '8049fcfb9fa66220a3f4ffbfb336d6d6', '8049fdffcbbd7720a3f4ffbfb336d6d6'),
    (5168324, '6b7d9197ac062944626259700a95bb9b', 'cbdff59d9bb33944826259700a95bb9b'),
    (5168340, 'c03447e56818fefd7e1255122701df02', 'c03fc7ed8018fefd7e1255122701df02'),
    (5168356, '8081f61ea5d6861002fcfff74b435272', '80c1ff5fedbd931002fcfff74b435272'),
    (5168372, '80d009ca136022006448803ffec517ff', '80d009ec13b036006548803ffec517ff'),
    (5168388, '80160822011006000080203000020401', '80160862011014000080203000020401'),
    (5170068, '90c1030b4ee0ebf1f141c98ef8480224', '90e1830d4ee0ebf1f141c98ef8480224'),
    (5170084, '905f6c80c0af02000016008204bfe006', '905f7080c0af02000016008204bfe006'),
    (5170100, '8087ff06373d1a3960fc4fff0eaced5f', '80c7ffc6ef3d343980fc4fff0eaced5f'),
    (5170116, '80463e01b501c800007c0ce6a0510e02', '80c64f41ed031001007c0ce6a0510e02'),
    (5170132, '1080020404e0af298000f68ff4400800', '1020030b04e0af298000f68ff4400800'),
    (5170148, '90bf3c31807f010000060ab0006ff03f', '90bf6c31807f010000060ab0006ff03f'),
    (5170164, '9cfea7ff7be961ef6c18510a261b1c9e', '9cfecfffffbdedde7c18510a231b1c9e'),
    (5170180, '905fd890803ff0a181c9f50ff9bd4fff', '905ff090803ff0a181c9f50ff9bd4fff'),
    (5171860, '801858810003041020801e0a4040c040', '801870810006041020801e0a4040c040'),
    (5171876, '90e68b0a0ad2fbfd7f3fd80d77aaa000', '90e68b0d0ad2fbfd7f3fd80d77aaa000'),
    (5171892, '800935e0a8018800007c0c56f0160200', '804936e0d801c800007c0c56f0160200'),
    (5171956, '903d5440803f00000436c4eea57677fb', '903f6c40803f00000436c4eea57677fb'),
    (5173748, '1080010202c0a3000000400800000000', '10e0810602c0a3000000400800000000'),
    (6451348, '40000c40010800630000000000d030f3', '40000f30030800630000000000d030f3'),
    (6451364, '801620ce03612e008000643f03000437', '801620f103f136008000643f03000437'),
    (6451380, '8032b0a00007041000000e18020040f0', '8032d8a0000c041000000e18020040f0'),
    (6451396, '801618e682201c004000f23a01000013', '801618a6832032004000f23a01000013'),
    (6452244, '8014281503a12a00a100ebbfb8f4c000', '801428da03613500c100ebbfb8f4c000'),
    (6452260, '80dccfdc60b5061903fcff63eb03c2ff', '80dcffdfecbd072103fcff63eb03c2ff'),
    (6452276, '801fd8f787853020e28ceffff3bcbcb0', '801ff8fd879d3728e38ceffff3bcbcb0'),
    (6452292, '804667006105cc7a807c0ce652480c00', '80c69f407109126ba07c0ce652480c00'),
    (6453140, '90c2030c8ec003e9fbfb0184f4f08fe4', '90e2830d8ec003e9fbfb0184f4f08fe4'),
    (6453156, '808bfd402209d42840fc2fba34b6363f', '80cbfec0e20d262940fc2fba34b6363f'),
    (6453172, '8092fb071437801000f89fc157d1e38b', '8052fc09bc7dc01000f89fc157d1e38b'),
    (6453188, '90e2830c8c4ffce901010560027f710b', '90e2830d8c4ffce901010560027f710b'),
    (6454036, '1020030846f0c3c10000408f9c400000', '10e0830d48f0c3c10000408f9c400000'),
    (6454052, '80600380180044000064001270666666', '80200480380044000064001270666666'),
    (6454084, '804c2d204101c800007c0a7a6a5e2800', '808c2e605d011401007c0a7a6a5e2800'),
    (6773908, '10e1030948f003487041010036fb0df9', '10e1830d48f003487041010036fb0df9'),
    (6773924, 'f06003183e700100685b008011fd670f', 'f0e0031e3e700100685b008011fd670f'),
    (6774356, 'd0408b0f88c0d2da1000eacf9fa80000', 'd0e08b0f8ac0d2da1000eacf9fa80000'),
    (6774372, '903f5040805fa08316ffcf6e813fffff', '903f6c40805fa08316ffcf6e813fffff'),
    (6854548, 'd0239f0e4ab0b1fcdf8350b29fbd2b40', 'd0e39f0e4cb0b1fcdf8350b29fbd2b40'),
]


def _die(msg, code=2):
    print(json.dumps({"ok": False, "error": msg}, ensure_ascii=False))
    sys.exit(code)


def _out(obj):
    print(json.dumps(obj, ensure_ascii=False))


def raw_bundle(data: bytes, gran: int = 262144) -> bytes:
    """Uncompressed Oodle-shaped bundle (same helper used by patch_fullmap.py)."""
    blocks = [data[i : i + gran] for i in range(0, len(data), gran)] or [b""]
    chunks = [b"\xcc\x06" + bytes(b) for b in blocks]
    sizes = [len(c) for c in chunks]
    head = struct.pack(
        "<IIQQII4I", 8, 1, len(data), sum(sizes), len(chunks), gran, 0, 0, 0, 0
    ) + struct.pack("<%dI" % len(sizes), *sizes)
    return struct.pack("<III", len(data), sum(sizes), len(head)) + head + b"".join(chunks)


def _write_atomic(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def bak_root(game):
    return os.path.join(game, BAK_DIR_NAME)


def open_store(game):
    arc = poeidx.open_archive(game)
    idx = poeidx.decompress_bundle(arc.read_file("Bundles2/_.index.bin"))
    bundles, files, _ = poeidx.parse_index(idx)
    st = object.__new__(poeget.Store)
    st.g = arc
    st.bundles = bundles
    st.files = files
    st.paths = []
    st.cache = OrderedDict()
    st._cache_bytes = 0
    st._max_cache_bytes = 512 * 1024 * 1024
    return st


def resolve_path(st, path):
    h = poeget.murmur64a(path.lower().encode())
    ent = st.files.get(h)
    if ent is None:
        raise RuntimeError("index missing " + path)
    bi, off, sz = ent
    return bi, off, sz, st.bundles[bi][0]


def _live_bundle_path(st, game, rel_bundle):
    live = os.path.join(game, *rel_bundle.split("/"))
    if hasattr(st.g, "resolve"):
        rp = st.g.resolve(rel_bundle)
        if rp:
            live = rp
    return live


def classify(tex: bytes) -> str:
    """Return gold / stock / mixed / unknown for the MyPlayer blocks."""
    gold = stock = other = 0
    for off, o, g in BLOCKS:
        cur = tex[off : off + 16].hex()
        if cur == g:
            gold += 1
        elif cur == o:
            stock += 1
        else:
            other += 1
    if other:
        return "unknown"
    if gold == len(BLOCKS):
        return "gold"
    if stock == len(BLOCKS):
        return "stock"
    return "mixed"


def _swap(tex: bytes, to_gold: bool) -> bytes:
    out = bytearray(tex)
    for off, o, g in BLOCKS:
        out[off : off + 16] = bytes.fromhex(g if to_gold else o)
    return bytes(out)


def _load(game):
    st = open_store(game)
    bi, off, sz, bname = resolve_path(st, PATH)
    tex = st.get(PATH)
    if tex is None:
        raise RuntimeError("cannot read " + PATH + " from bundle " + bname)
    rel = "Bundles2/" + bname + ".bundle.bin"
    return st, off, sz, bname, rel, tex


def status(game):
    st, off, sz, bname, rel, tex = _load(game)
    state = classify(tex)
    bak = bak_root(game)
    return {
        "ok": True,
        "applied": state == "gold",
        "state": state,
        "bundle": bname,
        "hasBackup": os.path.isfile(os.path.join(bak, MANIFEST)),
        "backupDir": bak,
    }


def _rewrite(st, game, rel, off, sz, tex, new_tex):
    host = bytearray(poeidx.decompress_bundle(st.g.read_file(rel)))
    if off + sz > len(host) or bytes(host[off : off + sz]) != tex:
        raise RuntimeError("bundle slice mismatch vs extracted file (index stale?)")
    if len(new_tex) != sz:
        raise RuntimeError("texture size changed")
    host[off : off + sz] = new_tex
    nb = raw_bundle(bytes(host))
    if poeidx.decompress_bundle(nb) != bytes(host):
        raise RuntimeError("round-trip verify failed")
    return nb


def apply(game):
    t0 = time.time()
    st, off, sz, bname, rel, tex = _load(game)
    state = classify(tex)
    if state == "gold":
        return {"ok": True, "applied": True, "changed": False, "state": state,
                "bundle": bname, "message": "already gold", "seconds": round(time.time() - t0, 2)}
    if state == "unknown":
        raise RuntimeError("个人定位贴图与已知原版不一致（游戏可能已更新），未修改任何文件")
    new_tex = _swap(tex, True)
    if classify(new_tex) != "gold":
        raise RuntimeError("internal: gold blocks did not apply")
    nb = _rewrite(st, game, rel, off, sz, tex, new_tex)

    bak = bak_root(game)
    live = _live_bundle_path(st, game, rel)
    bak_bundle = os.path.join(bak, *rel.split("/"))
    with open(live, "rb") as rf:
        _write_atomic(bak_bundle, rf.read())
    manifest = {
        "version": 1,
        "path": PATH,
        "bundle": bname,
        "offset": off,
        "size": sz,
        "files": [rel],
        "beforeState": state,
        "backupSha256": hashlib.sha256(open(bak_bundle, "rb").read()).hexdigest(),
        "appliedAt": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }
    _write_atomic(os.path.join(bak, MANIFEST), (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode())
    _write_atomic(live, nb)
    # verify
    chk = open_store(game).get(PATH)
    if chk is None or classify(chk) != "gold":
        raise RuntimeError("写入后校验失败")
    return {"ok": True, "applied": True, "changed": True, "state": "gold", "bundle": bname,
            "backupDir": bak, "seconds": round(time.time() - t0, 2),
            "message": "player marker recolored gold"}


def restore(game):
    t0 = time.time()
    st, off, sz, bname, rel, tex = _load(game)
    state = classify(tex)
    if state == "stock":
        return {"ok": True, "applied": False, "changed": False, "state": state, "bundle": bname,
                "message": "already stock; left the current bundle unchanged", "seconds": round(time.time() - t0, 2)}
    if state == "unknown":
        raise RuntimeError("个人定位贴图不是本助手写入的金色版本，未用旧备份覆盖当前文件")
    new_tex = _swap(tex, False)
    if classify(new_tex) != "stock":
        raise RuntimeError("internal: restore blocks did not apply")

    live = _live_bundle_path(st, game, rel)
    bak_bundle = os.path.join(bak_root(game), *rel.split("/"))
    restored_from = "content"
    wrote = False
    if os.path.isfile(bak_bundle):
        bak_raw = open(bak_bundle, "rb").read()
        try:
            bak_host = poeidx.decompress_bundle(bak_raw)
        except Exception:
            bak_host = None
        host = bytearray(poeidx.decompress_bundle(st.g.read_file(rel)))
        if bak_host is not None and len(bak_host) == len(host) and off + sz <= len(host):
            candidate = bytearray(host)
            candidate[off : off + sz] = new_tex
            if bytes(candidate) == bak_host and classify(bytes(bak_host[off : off + sz])) == "stock":
                _write_atomic(live, bak_raw)
                restored_from = "backup"
                wrote = True
    if not wrote:
        nb = _rewrite(st, game, rel, off, sz, tex, new_tex)
        _write_atomic(live, nb)
    chk = open_store(game).get(PATH)
    if chk is None or classify(chk) != "stock":
        raise RuntimeError("还原后校验失败")
    return {"ok": True, "applied": False, "changed": True, "state": "stock", "bundle": bname,
            "restoredFrom": restored_from, "seconds": round(time.time() - t0, 2),
            "message": "player marker restored"}


def main(argv):
    if len(argv) < 3 or argv[1] not in ("status", "apply", "restore"):
        _die("usage: patch_marker_gold.py status|apply|restore <game_dir>")
    cmd, game = argv[1], argv[2]
    if not os.path.isdir(os.path.join(game, "Bundles2")):
        _die("Bundles2 missing; not a POE2 install: " + game)
    try:
        if cmd == "status":
            _out(status(game))
        elif cmd == "apply":
            _out(apply(game))
        else:
            _out(restore(game))
    except Exception as e:
        print(json.dumps({"ok": False, "error": "%s: %s" % (type(e).__name__, e)}, ensure_ascii=False))
        sys.exit(1)


if __name__ == "__main__":
    main(sys.argv)
