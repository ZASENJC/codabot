//! 观测 UU 远程的连接状态。只读，不点击或修改 UU。
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

pub use platform::watch;

/// 界面树的深度和节点上限，超出按读不到处理。
const maxDepth: usize = 25;
const maxNodes: usize = 2048;

#[derive(Clone, Default)]
pub struct Observation {
    pub running: bool,
    /// 有人连入的任一信号成立。没有信号不代表没有人
    pub present: bool,
    /// 「本机被控中」列表里的控制设备，读不到时为空
    pub controllers: Vec<String>,
    /// UU 正在推送的屏幕
    pub streaming: Option<u32>,
    /// 代替控制设备注入鼠标的进程
    pub injector: Option<i32>,
}

#[derive(PartialEq)]
enum Role {
    Table,
    Row,
    Other,
}

/// UU 界面的一个元素，只保留识别所需的信息。
struct Node {
    role: Role,
    text: Option<String>,
    children: Vec<Node>,
}

impl Node {
    fn texts(&self) -> Vec<&str> {
        let own = self.text.as_deref().filter(|text| !text.is_empty());
        own.into_iter().chain(self.children.iter().flat_map(Self::texts)).collect()
    }

    /// 自身与全部后代。
    fn all(&self) -> Vec<&Node> {
        std::iter::once(self).chain(self.children.iter().flat_map(Self::all)).collect()
    }
}

/// 只认与「本机被控中」标题同级的列表。其他设备的详情页有同样的列表，列的是控制那台设备的人。
fn controllerNames(windows: &[Node]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let pages = windows.iter().flat_map(Node::all).filter(|node| {
        node.children.iter().any(|child| child.text.as_deref() == Some("本机被控中"))
    });
    let tables = pages.flat_map(|page| &page.children).filter(|node| node.role == Role::Table);
    for row in tables.flat_map(Node::all).filter(|node| node.role == Role::Row) {
        let texts = row.texts();
        if !texts.contains(&"远程控制") {
            continue;
        }
        let name = texts.iter().find(|text| **text != "远程控制" && !text.starts_with("连接时长"));
        if let Some(name) = name.filter(|name| !names.iter().any(|known| known == *name)) {
            names.push((*name).to_owned());
        }
    }
    names
}
