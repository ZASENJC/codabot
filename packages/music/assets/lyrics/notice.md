# Vendored lyrics tables

Target filenames map to the source resources as follows: `jaHomophones.txt` → `ja-homophones.txt`, `jaReadingsV1.txt` → `ja-readings-v1.txt`, and `jaCostsV1.bin` → `ja-costs-v1.bin`. The readings and cost matrix are derived from mecab-ipadic; the notice below applies. `pool.txt` and `pinyin.txt` retain their names and are also embedded verbatim as strings in `../../src/lyrics/chineseData.ts` for synchronous default processing. `license.txt` contains the tone-music project license.

These tables were generated upstream. When refreshing them, preserve the source mappings and license notices below.

| File | Contents | Source |
|---|---|---|
| `pool.txt` | Chinese replacement pool, in priority order | the local `lyrics-tools` checkout (`common-chars.mjs`, MIT) |
| `pinyin.txt` | toned syllable → characters, one entry per reading | pinyin-pro (MIT) |
| `ja-homophones.txt` | same-reading Japanese word groups | kuromoji / mecab-ipadic-2.7.0-20070801 |

Only characters and readings are stored: no pinyin-pro or kuromoji code, and no dictionary
files, ship with the site. The tables exist because the browser has no pinyin or morphological
analyser of its own.

## mecab-ipadic notice

```
mecab-ipadic-2.7.0-20070801

Copyright 2000, 2001, 2002, 2003 Nara Institute of Science
and Technology.  All Rights Reserved.

Use, reproduction, and distribution of this software is permitted.
Any copy of this software, whether in its original form or modified,
must include both the above copyright notice and the following
paragraphs.

Nara Institute of Science and Technology (NAIST),
the copyright holders, disclaims all warranties with regard to this
software, including all implied warranties of merchantability and
fitness, in no event shall NAIST be liable for any special, indirect or
consequential damages or any damages whatsoever resulting from loss of
use, data or profits, whether in an action of contract, negligence or
other tortuous action, arising out of or in connection with the use or
performance of this software.
```
