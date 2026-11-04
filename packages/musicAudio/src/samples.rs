//! Fixed-size, shared PCM blocks; browser workers seal blocks into temporary OPFS.
use crate::block_store::{self, DiskBlock};
use std::{ops::Range, sync::Arc};
pub const BLOCK: usize = 16_384;
#[derive(Debug)]
enum Block {
    Memory(Vec<f32>),
    Disk(DiskBlock),
}
impl Block {
    fn data(&self) -> Vec<f32> {
        match self {
            Self::Memory(v) => v.clone(),
            Self::Disk(d) => block_store::read(d),
        }
    }
    fn at(&self, i: usize) -> f32 {
        match self {
            Self::Memory(v) => v[i],
            Self::Disk(d) => block_store::at(d, i),
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct Samples {
    blocks: Vec<Arc<Block>>,
    len: usize,
    dirty: Option<usize>,
}
impl Samples {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        (0..self.len).map(|i| self.at(i))
    }
    pub fn blocks(&self) -> impl Iterator<Item = Vec<f32>> + '_ {
        self.blocks.iter().map(|b| b.data())
    }
    pub fn last(&self) -> Option<f32> {
        self.len.checked_sub(1).map(|i| self.at(i))
    }
    pub fn at(&self, i: usize) -> f32 {
        self.blocks[i / BLOCK].at(i % BLOCK)
    }
    fn seal(&mut self, i: usize) {
        if !block_store::enabled() {
            return;
        }
        if let Block::Memory(data) = self.blocks[i].as_ref() {
            if let Some(disk) = block_store::write(data) {
                self.blocks[i] = Arc::new(Block::Disk(disk));
            }
        }
    }
    pub fn seal_all(&mut self) {
        for i in 0..self.blocks.len() {
            self.seal(i);
        }
        self.dirty = None;
    }
    pub fn set(&mut self, i: usize, value: f32) {
        let index = i / BLOCK;
        if self.dirty != Some(index) {
            if let Some(old) = self.dirty.take() {
                self.seal(old);
            }
            self.dirty = Some(index);
        }
        if Arc::get_mut(&mut self.blocks[index]).is_none()
            || matches!(self.blocks[index].as_ref(), Block::Disk(_))
        {
            self.blocks[index] = Arc::new(Block::Memory(self.blocks[index].data()));
        }
        if let Some(Block::Memory(data)) = Arc::get_mut(&mut self.blocks[index]) {
            data[i % BLOCK] = value;
        }
    }
    pub fn push(&mut self, value: f32) {
        if self.len.is_multiple_of(BLOCK) {
            if !self.blocks.is_empty() {
                self.seal(self.blocks.len() - 1);
            }
            self.blocks
                .push(Arc::new(Block::Memory(Vec::with_capacity(BLOCK))));
        }
        let i = self.blocks.len() - 1;
        if Arc::get_mut(&mut self.blocks[i]).is_none()
            || matches!(self.blocks[i].as_ref(), Block::Disk(_))
        {
            self.blocks[i] = Arc::new(Block::Memory(self.blocks[i].data()));
        }
        if let Some(Block::Memory(data)) = Arc::get_mut(&mut self.blocks[i]) {
            data.push(value);
            self.len += 1;
        }
    }
    pub fn extend(&mut self, values: impl IntoIterator<Item = f32>) {
        for value in values {
            if block_store::has_error() {
                break;
            }
            self.push(value);
        }
    }
    pub fn slice(&self, range: Range<usize>) -> Self {
        if range.start == 0 && range.end == self.len {
            return self.clone();
        }
        (range.start..range.end).map(|i| self.at(i)).collect()
    }
    pub fn copy(&self, start: usize, dest: &mut [f32]) {
        for (i, value) in dest.iter_mut().enumerate() {
            *value = self.at(start + i);
        }
    }
    pub fn truncate(&mut self, len: usize) {
        if len >= self.len {
            return;
        }
        self.blocks.truncate(len.div_ceil(BLOCK));
        self.len = len;
        self.dirty = None;
        if !len.is_multiple_of(BLOCK) {
            if let Some(last) = self.blocks.last_mut() {
                let mut data = last.data();
                data.truncate(len % BLOCK);
                *last = Arc::new(Block::Memory(data));
            }
        }
    }
    pub fn map(&mut self, mut f: impl FnMut(usize, f32) -> f32) {
        for i in 0..self.blocks.len() {
            if block_store::has_error() {
                break;
            }
            let mut data = self.blocks[i].data();
            for (j, value) in data.iter_mut().enumerate() {
                *value = f(i * BLOCK + j, *value);
            }
            self.blocks[i] = Arc::new(Block::Memory(data));
            self.seal(i);
            crate::progress::report("edit", ((i + 1) * BLOCK).min(self.len), self.len);
        }
    }
}
impl FromIterator<f32> for Samples {
    fn from_iter<T: IntoIterator<Item = f32>>(values: T) -> Self {
        let mut s = Self::new();
        s.extend(values);
        s.seal_all();
        s
    }
}
impl From<Vec<f32>> for Samples {
    fn from(v: Vec<f32>) -> Self {
        v.into_iter().collect()
    }
}
impl PartialEq for Samples {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

