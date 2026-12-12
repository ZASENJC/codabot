//! 将短文本编码为二维码 SVG 数据地址。容量不足时由调用方映射为宿主错误。
pub(super) fn encodeUriComponent(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(*byte as char),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

pub(super) fn svgDataUrl(text: &str) -> Option<String> {
    const ecCodewordsL: [usize; 11] = [0, 7, 10, 15, 20, 26, 18, 20, 24, 30, 18];
    const numBlocksL: [usize; 11] = [0, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4];
    const totalCodewords: [usize; 11] = [0, 26, 44, 70, 100, 134, 172, 196, 242, 292, 346];
    const alignmentPositions: [&[usize]; 11] = [
        &[],
        &[],
        &[6, 18],
        &[6, 22],
        &[6, 26],
        &[6, 30],
        &[6, 34],
        &[6, 22, 38],
        &[6, 24, 42],
        &[6, 26, 46],
        &[6, 28, 50],
    ];
    const formatCoords: [(usize, usize); 15] = [
        (8, 0),
        (8, 1),
        (8, 2),
        (8, 3),
        (8, 4),
        (8, 5),
        (8, 7),
        (8, 8),
        (7, 8),
        (5, 8),
        (4, 8),
        (3, 8),
        (2, 8),
        (1, 8),
        (0, 8),
    ];
    let mut gfExp = [0u8; 512];
    let mut gfLog = [0u8; 256];
    let mut gfVal = 1u16;
    for (i, slot) in gfExp.iter_mut().enumerate().take(255) {
        *slot = gfVal as u8;
        gfLog[gfVal as usize] = i as u8;
        gfVal = (gfVal << 1) ^ if (gfVal & 0x80) != 0 { 0x11d } else { 0 };
    }
    for i in 255..512 {
        gfExp[i] = gfExp[i - 255];
    }
    let gfMul = |a: u8, b: u8| -> u8 {
        if a == 0 || b == 0 {
            0
        } else {
            gfExp[usize::from(gfLog[usize::from(a)]) + usize::from(gfLog[usize::from(b)])]
        }
    };

    let data = text.as_bytes();
    let mut version = 1usize;
    while version <= 10 {
        let dataCap = totalCodewords[version] - ecCodewordsL[version] * numBlocksL[version];
        let lenBits = if version <= 9 { 8 } else { 16 };
        if 4 + lenBits + data.len() * 8 <= dataCap * 8 {
            break;
        }
        version += 1;
    }
    if version > 10 {
        return None;
    }
    let numBlocks = numBlocksL[version];
    let ecPerBlock = ecCodewordsL[version];
    let totalCw = totalCodewords[version];
    let totalDataCw = totalCw - ecPerBlock * numBlocks;

    let mut bits = Vec::with_capacity(totalDataCw * 8);
    let pushBits = |buf: &mut Vec<u8>, val: usize, len: usize| {
        for i in (0..len).rev() {
            buf.push(((val >> i) & 1) as u8);
        }
    };
    pushBits(&mut bits, 0b0100, 4);
    let sliceLen = data.len().min(totalDataCw.saturating_sub(2));
    pushBits(&mut bits, sliceLen, if version <= 9 { 8 } else { 16 });
    for &byte in &data[..sliceLen] {
        pushBits(&mut bits, usize::from(byte), 8);
    }
    let remTerm = (totalDataCw * 8).saturating_sub(bits.len()).min(4);
    pushBits(&mut bits, 0, remTerm);
    while !bits.len().is_multiple_of(8) {
        bits.push(0);
    }
    let mut codewords = Vec::with_capacity(totalDataCw);
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | bit;
        }
        codewords.push(byte);
    }
    let mut padByte = 0xecu8;
    while codewords.len() < totalDataCw {
        codewords.push(padByte);
        padByte ^= 0xec ^ 0x11;
    }

    let mut generator = vec![1u8];
    for &gf in gfExp.iter().take(ecPerBlock) {
        let mut next = vec![0u8; generator.len() + 1];
        for (j, &g) in generator.iter().enumerate() {
            next[j] ^= g;
            next[j + 1] ^= gfMul(g, gf);
        }
        generator = next;
    }

    let mut blocks: Vec<Vec<u8>> = Vec::with_capacity(numBlocks);
    let mut ecBlocks: Vec<Vec<u8>> = Vec::with_capacity(numBlocks);
    let shortLen = totalDataCw / numBlocks;
    let numShort = numBlocks - (totalDataCw % numBlocks);
    let mut offset = 0usize;
    for b in 0..numBlocks {
        let len = shortLen + if b < numShort { 0 } else { 1 };
        let block = codewords[offset..offset + len].to_vec();
        offset += len;
        let mut rem = vec![0u8; ecPerBlock];
        for &cw in &block {
            let factor = cw ^ rem[0];
            rem.copy_within(1.., 0);
            rem[ecPerBlock - 1] = 0;
            for j in 0..ecPerBlock {
                rem[j] ^= gfMul(generator[j + 1], factor);
            }
        }
        blocks.push(block);
        ecBlocks.push(rem);
    }

    let mut finalCw = Vec::with_capacity(totalCw);
    for i in 0..=shortLen {
        for block in &blocks {
            if i < block.len() {
                finalCw.push(block[i]);
            }
        }
    }
    for i in 0..ecPerBlock {
        for ecBlock in &ecBlocks {
            finalCw.push(ecBlock[i]);
        }
    }

    let matrixSize = version * 4 + 17;
    let mut grid = vec![vec![0u8; matrixSize]; matrixSize];
    let mut isFunction = vec![vec![0u8; matrixSize]; matrixSize];
    let setModule =
        |grid: &mut [Vec<u8>], isFunc: &mut [Vec<u8>], r: usize, c: usize, val: bool| {
            grid[r][c] = u8::from(val);
            isFunc[r][c] = 1;
        };
    let drawFinder = |grid: &mut [Vec<u8>], isFunc: &mut [Vec<u8>], r: isize, c: isize| {
        for dy in -1isize..=7 {
            for dx in -1isize..=7 {
                let y = r + dy;
                let x = c + dx;
                if y >= 0 && (y as usize) < matrixSize && x >= 0 && (x as usize) < matrixSize {
                    let inOuter = (0..=6).contains(&dy)
                        && (0..=6).contains(&dx)
                        && (dy == 0 || dy == 6 || dx == 0 || dx == 6);
                    let inInner = (2..=4).contains(&dy) && (2..=4).contains(&dx);
                    setModule(grid, isFunc, y as usize, x as usize, inOuter || inInner);
                }
            }
        }
    };
    drawFinder(&mut grid, &mut isFunction, 0, 0);
    drawFinder(&mut grid, &mut isFunction, 0, (matrixSize - 7) as isize);
    drawFinder(&mut grid, &mut isFunction, (matrixSize - 7) as isize, 0);
    for i in 8..(matrixSize - 8) {
        setModule(&mut grid, &mut isFunction, 6, i, i.is_multiple_of(2));
        setModule(&mut grid, &mut isFunction, i, 6, i.is_multiple_of(2));
    }
    for &r in alignmentPositions[version] {
        for &c in alignmentPositions[version] {
            if (r == 6 && c == 6)
                || (r == 6 && c == matrixSize - 7)
                || (r == matrixSize - 7 && c == 6)
            {
                continue;
            }
            for dy in -2isize..=2 {
                for dx in -2isize..=2 {
                    setModule(
                        &mut grid,
                        &mut isFunction,
                        (r as isize + dy) as usize,
                        (c as isize + dx) as usize,
                        dy.abs().max(dx.abs()) != 1,
                    );
                }
            }
        }
    }
    for (i, row) in isFunction.iter_mut().enumerate().take(9) {
        if i != 6 {
            row[8] = 1;
        }
    }
    for (i, cell) in isFunction[8].iter_mut().enumerate().take(9) {
        if i != 6 {
            *cell = 1;
        }
    }
    for i in 0..8 {
        isFunction[8][matrixSize - 1 - i] = 1;
        isFunction[matrixSize - 1 - i][8] = 1;
    }
    setModule(&mut grid, &mut isFunction, matrixSize - 8, 8, true);
    if version >= 7 {
        let mut rem = version;
        for _ in 0..12 {
            rem = (rem << 1) ^ ((rem >> 11) * 0x1f25);
        }
        let vBits = (version << 12) | rem;
        for i in 0..18 {
            let bit = ((vBits >> i) & 1) != 0;
            let a = matrixSize - 11 + (i % 3);
            let b = i / 3;
            setModule(&mut grid, &mut isFunction, a, b, bit);
            setModule(&mut grid, &mut isFunction, b, a, bit);
        }
    }

    let mut bitIdx = 0usize;
    let mut right = (matrixSize - 1) as isize;
    while right >= 1 {
        if right == 6 {
            right = 5;
        }
        for vert in 0..matrixSize {
            for j in 0..2 {
                let c = (right - j as isize) as usize;
                let upward = ((right + 1) & 2) == 0;
                let r = if upward { matrixSize - 1 - vert } else { vert };
                if isFunction[r][c] == 0 {
                    let bit = if bitIdx < finalCw.len() * 8 {
                        (finalCw[bitIdx >> 3] >> (7 - (bitIdx & 7))) & 1
                    } else {
                        0
                    };
                    bitIdx += 1;
                    grid[r][c] = bit ^ u8::from((r + c).is_multiple_of(2));
                }
            }
        }
        right -= 2;
    }

    let dataBits = 0b01000usize;
    let mut rem = dataBits;
    for _ in 0..10 {
        rem = (rem << 1) ^ ((rem >> 9) * 0x537);
    }
    let fmt = ((dataBits << 10) | rem) ^ 0x5412;
    for (i, &(r, c)) in formatCoords.iter().enumerate() {
        let bit = ((fmt >> i) & 1) as u8;
        grid[r][c] = bit;
        if i < 8 {
            grid[8][matrixSize - 1 - i] = bit;
        } else {
            grid[matrixSize - 15 + i][8] = bit;
        }
    }

    let pad = 2usize;
    let viewSize = matrixSize + pad * 2;
    let mut d = String::new();
    for (r, row) in grid.iter().enumerate() {
        let mut c = 0usize;
        while c < row.len() {
            if row[c] == 0 {
                c += 1;
                continue;
            }
            let mut len = 1usize;
            while c + len < row.len() && row[c + len] != 0 {
                len += 1;
            }
            use std::fmt::Write as _;
            let _ = write!(d, "M{},{}h{}v1h-{}z", c + pad, r + pad, len, len);
            c += len;
        }
    }
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {viewSize} {viewSize}\" width=\"200\" height=\"200\"><rect width=\"100%\" height=\"100%\" fill=\"#FFFFFF\"/><path d=\"{d}\" fill=\"#18181B\"/></svg>"
    );
    Some(format!(
        "data:image/svg+xml;utf8,{}",
        encodeUriComponent(&svg)
    ))
}
