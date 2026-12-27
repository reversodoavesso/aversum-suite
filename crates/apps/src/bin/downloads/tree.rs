//! The files of a torrent as folders that open and close, each with a mark for all that is in it.

/// A folder or a file. The files of a folder stand next to each other in [`Tree::order`].
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    pub depth: usize,
    files: std::ops::Range<usize>,
    /// Of a folder: the first node after what is in it.
    end: Option<usize>,
    pub bytes: u64,
}

impl Node {
    pub fn is_folder(&self) -> bool {
        self.end.is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    None,
    Some,
    All,
}

/// Zeros between two files, that some programs put in a torrent so that each file begins with a piece. They are at no web address, and
/// nobody chooses them.
pub fn is_filling<'a>(mut path: impl Iterator<Item = &'a str>) -> bool {
    path.next().is_some_and(|first| first.starts_with(".____padding_file") || first.starts_with("_____padding_file"))
}

pub struct Tree {
    /// Which file each place is, by path.
    order: Vec<usize>,
    pub nodes: Vec<Node>,
    /// By node, for folders.
    open: Vec<bool>,
    /// By file.
    on: Vec<bool>,
    sizes: Vec<u64>,
}

impl Tree {
    pub fn new(files: &[(String, u64)]) -> Self {
        let paths: Vec<Vec<&str>> = files.iter().map(|(p, _)| p.split(['/', '\\']).filter(|s| !s.is_empty()).collect()).collect();
        let mut order: Vec<usize> = (0..files.len()).collect();
        order.sort_by_cached_key(|i| paths[*i].iter().map(|s| s.to_lowercase()).collect::<Vec<_>>());
        let (mut nodes, mut above) = (Vec::<Node>::new(), Vec::<(usize, &str)>::new());
        for (at, &i) in order.iter().enumerate() {
            let (name, folders) = paths[i].split_last().map_or(("", &[][..]), |(n, f)| (*n, f));
            let same = above.iter().zip(folders).take_while(|(a, f)| a.1 == **f).count();
            let next = nodes.len();
            for (folder, _) in above.drain(same..) {
                nodes[folder].end = Some(next);
            }
            for folder in &folders[same..] {
                above.push((nodes.len(), folder));
                nodes.push(Node { name: (*folder).into(), depth: above.len() - 1, files: at..at, end: Some(0), bytes: 0 });
            }
            for (folder, _) in &above {
                nodes[*folder].files.end = at + 1;
                nodes[*folder].bytes += files[i].1;
            }
            nodes.push(Node { name: name.into(), depth: above.len(), files: at..at + 1, end: None, bytes: files[i].1 });
        }
        let next = nodes.len();
        for (folder, _) in above {
            nodes[folder].end = Some(next);
        }
        // Many folders are easier to choose from while they are closed.
        let open = nodes.iter().map(|n| n.depth == 0 && nodes.len() <= 200 && !is_filling(std::iter::once(n.name.as_str()))).collect();
        Self { order, open, nodes, on: vec![true; files.len()], sizes: files.iter().map(|f| f.1).collect() }
    }

    /// The nodes that show.
    pub fn rows(&self) -> Vec<usize> {
        let (mut rows, mut i) = (Vec::new(), 0);
        while let Some(node) = self.nodes.get(i) {
            rows.push(i);
            i = node.end.filter(|_| !self.open[i]).unwrap_or(i + 1);
        }
        rows
    }

    pub fn is_open(&self, node: usize) -> bool {
        self.open[node]
    }

    pub fn fold(&mut self, node: usize, open: bool) {
        if let Some(o) = self.open.get_mut(node) {
            *o = open;
        }
    }

    pub fn mark(&self, node: usize) -> Mark {
        let files = &self.order[self.nodes[node].files.clone()];
        match files.iter().filter(|f| self.on[**f]).count() {
            0 => Mark::None,
            n if n == files.len() => Mark::All,
            _ => Mark::Some,
        }
    }

    pub fn set(&mut self, node: usize, on: bool) {
        if let Some(node) = self.nodes.get(node) {
            self.order[node.files.clone()].iter().for_each(|f| self.on[*f] = on);
        }
    }

    pub fn set_all(&mut self, on: bool) {
        self.on.fill(on);
    }

    /// The files that are on, by their number in the torrent.
    pub fn chosen(&self) -> Vec<usize> {
        self.on.iter().enumerate().filter_map(|(i, on)| on.then_some(i)).collect()
    }

    pub fn bytes(&self) -> u64 {
        self.chosen().into_iter().map(|i| self.sizes[i]).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Tree {
        Tree::new(&[("T2/b.mkv", 5), ("leia.txt", 1), ("T1/x/c.srt", 2), ("T1/a.mkv", 7)].map(|(p, s)| (p.to_owned(), s)))
    }

    fn drawn(t: &Tree) -> Vec<String> {
        t.rows().iter().map(|&i| format!("{}{} {}", " ".repeat(t.nodes[i].depth), t.nodes[i].name, t.nodes[i].bytes)).collect()
    }

    #[test]
    fn files_stand_in_their_folders() {
        let mut t = tree();
        assert_eq!(drawn(&t), ["leia.txt 1", "T1 9", " a.mkv 7", " x 2", "T2 5", " b.mkv 5"]);
        t.fold(3, true);
        assert_eq!(drawn(&t)[4], "  c.srt 2");
        t.fold(1, false);
        assert_eq!(drawn(&t), ["leia.txt 1", "T1 9", "T2 5", " b.mkv 5"], "a closed folder hides all that is in it");
        assert!(t.nodes[1].is_folder() && !t.nodes[0].is_folder());
    }

    #[test]
    fn the_filling_stays_closed() {
        let t = Tree::new(&[(".____padding_file/1", 5), ("a.mkv", 1)].map(|(p, s)| (p.to_owned(), s)));
        assert_eq!(drawn(&t), [".____padding_file 5", "a.mkv 1"]);
        assert!(is_filling(["_____padding_file_0_x"].into_iter()) && !is_filling(["a", ".____padding_file"].into_iter()) && !is_filling([].into_iter()));
    }

    #[test]
    fn a_folder_marks_what_is_in_it() {
        let mut t = tree();
        assert_eq!((t.bytes(), t.mark(1)), (15, Mark::All));
        t.set(3, false);
        assert_eq!((t.mark(3), t.mark(1), t.mark(0)), (Mark::None, Mark::Some, Mark::All));
        assert_eq!((t.chosen(), t.bytes()), (vec![0, 1, 3], 13));
        t.set(1, true);
        assert_eq!(t.mark(1), Mark::All);
        t.set_all(false);
        assert!(t.chosen().is_empty());
    }

    #[test]
    fn ten_thousand_files_start_closed() {
        let files: Vec<_> = (0..10_000).map(|i| (format!("G/p{}/f{i}", i / 100), 1u64)).collect();
        let t = Tree::new(&files);
        assert_eq!((t.rows().len(), t.nodes[0].bytes), (1, 10_000));
    }
}
