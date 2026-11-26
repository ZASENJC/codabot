use crate::schema;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{self, BufRead, Write};

struct Entry {
    line: String,
    parent: Option<usize>,
}

/// A validated, append-only tree. Original JSON rows are retained so saving does not
/// normalize timestamps, numbers in audit metadata, or explicit nulls.
pub struct SessionFile {
    header: String,
    version: u8,
    id: String,
    entries: Vec<Entry>,
    indices: HashMap<String, usize>,
}

fn invalid(line: usize, reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("line {line}: {reason}"))
}

fn decode(line: &str, number: usize, valid: fn(&Value) -> bool) -> io::Result<Value> {
    if line.contains('\n') {
        return Err(invalid(number, "expected one JSONL row"));
    }
    let value = schema::parse(line).map_err(|code| invalid(number, code))?;
    if !valid(&value) {
        return Err(invalid(number, "invalid_format"));
    }
    Ok(value)
}

fn row<'a>(
    input: &mut impl BufRead,
    buf: &'a mut Vec<u8>,
    number: usize,
) -> io::Result<Option<&'a str>> {
    buf.clear();
    if input.read_until(b'\n', buf)? == 0 {
        return Ok(None);
    }
    let bytes = buf
        .strip_suffix(b"\n")
        .ok_or_else(|| invalid(number, "missing final newline"))?;
    let line = std::str::from_utf8(bytes).map_err(|_| invalid(number, "invalid UTF-8"))?;
    Ok(Some(line))
}

impl SessionFile {
    /// Start a tree from a single C3 header row without the LF delimiter.
    pub fn new(header: &str) -> io::Result<Self> {
        let session = Self::open(header)?;
        session.writable()?;
        Ok(session)
    }

    fn open(header: &str) -> io::Result<Self> {
        let value = decode(header, 1, schema::header)?;
        Ok(Self {
            header: header.to_owned(),
            version: if value["version"].as_f64() == Some(1.) {
                1
            } else {
                2
            },
            id: value["id"].as_str().unwrap().to_owned(),
            entries: Vec::new(),
            indices: HashMap::new(),
        })
    }

    /// The final row must end in LF. Never expose a partial tree on an error.
    pub fn read(mut input: impl BufRead) -> io::Result<Self> {
        let mut buf = Vec::new();
        let header = row(&mut input, &mut buf, 1)?.ok_or_else(|| invalid(1, "missing header"))?;
        let mut session = Self::open(header)?;
        while let Some(line) = row(&mut input, &mut buf, session.entries.len() + 2)? {
            session.push(line)?;
        }
        Ok(session)
    }

    pub fn header(&self) -> &str {
        &self.header
    }

    pub fn version(&self) -> u8 {
        self.version
    }

    pub(crate) fn truncate(&mut self, length: usize) {
        self.indices.retain(|_, index| *index < length);
        self.entries.truncate(length);
    }

    /// 供宿主校验尚未挂到最终父节点的过渡日志行。引用关系在实际 append 时再核对。
    pub fn isEntry(value: &Value) -> bool {
        schema::entry(value)
    }

    /// 宿主在同一临界区追加后落盘，失败时回滚刚才追加的行与索引。
    pub fn appendThen<T>(
        &mut self,
        line: &str,
        commit: impl FnOnce(&Self) -> crate::kernel::Result<T>,
    ) -> crate::kernel::Result<T> {
        let length = self.entries.len();
        self.append(line)
            .map_err(|_| crate::KernelError("INVALID_ENTRY"))?;
        let result = commit(self);
        if result.is_err() {
            self.truncate(length);
        }
        result
    }

    fn writable(&self) -> io::Result<()> {
        if self.version == 1 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "legacy C3 session is read-only",
            ));
        }
        Ok(())
    }

    /// All entries, including inactive branches, in insertion order.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &str> {
        self.entries.iter().map(|e| e.line.as_str())
    }

    pub fn selectedLeaf(&self, leaf: Option<&str>) -> io::Result<Option<String>> {
        if let Some(id) = leaf {
            if !self.indices.contains_key(id) {
                return Err(io::Error::other("unknown session leaf"));
            }
            return Ok(Some(id.to_owned()));
        }
        #[derive(serde::Deserialize)]
        struct EntryId {
            id: String,
        }
        self.entries
            .last()
            .map(|e| {
                serde_json::from_str::<EntryId>(&e.line)
                    .map(|v| v.id)
                    .map_err(io::Error::other)
            })
            .transpose()
    }

    fn ancestors(&self, leaf: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(leaf, |&i| self.entries[i].parent)
    }

    /// Return the selected branch in chronological insertion order. An earlier entry
    /// may be selected to fork a new branch. None selects the last entry in the file.
    pub fn branch(&self, leaf: Option<&str>) -> io::Result<Vec<&str>> {
        let leaf = match leaf {
            None => self.entries.len().checked_sub(1),
            Some(id) => Some(*self.indices.get(id).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "unknown session leaf")
            })?),
        };
        let mut branch: Vec<_> = self
            .ancestors(leaf)
            .map(|i| self.entries[i].line.as_str())
            .collect();
        branch.reverse();
        Ok(branch)
    }

    /// Append to the parent named by the row, not implicitly to the current tip.
    /// Resolve all references before changing either the index or the history.
    pub fn append(&mut self, line: &str) -> io::Result<()> {
        self.writable()?;
        self.push(line)
    }

    fn push(&mut self, line: &str) -> io::Result<()> {
        let number = self.entries.len() + 2;
        let value = decode(line, number, schema::entry)?;
        let id = value["id"].as_str().unwrap();
        if id == self.id || self.indices.contains_key(id) {
            return Err(invalid(number, "duplicate id"));
        }
        let previous = |key: &str| {
            self.indices
                .get(key)
                .copied()
                .ok_or_else(|| invalid(number, "unknown entry reference"))
        };
        let parent = value["parentId"].as_str().map(previous).transpose()?;
        if let Some(target) = value["targetId"].as_str() {
            previous(target)?;
        }
        if let Some(from) = value["fromId"].as_str()
            && from != "root"
        {
            previous(from)?;
        }
        if let Some(kept) = value["firstKeptEntryId"].as_str()
            && kept != id
        {
            let index = previous(kept)?;
            if !self.ancestors(parent).any(|ancestor| ancestor == index) {
                return Err(invalid(number, "kept entry is not an ancestor"));
            }
        }
        self.indices.insert(id.to_owned(), self.entries.len());
        self.entries.push(Entry {
            line: line.to_owned(),
            parent,
        });
        Ok(())
    }

    /// Emit the whole tree to a caller-owned stream. Atomic replacement, if needed,
    /// is the host's responsibility; never stream directly onto the old snapshot.
    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        self.writable()?;
        for row in std::iter::once(self.header()).chain(self.entries()) {
            output.write_all(row.as_bytes())?;
            output.write_all(b"\n")?;
        }
        output.flush()
    }
}
