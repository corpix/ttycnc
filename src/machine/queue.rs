use std::collections::VecDeque;

#[derive(Debug)]
struct Entry<T> {
    len: usize,
    sync: bool,
    tag: T,
}

#[derive(Debug)]
pub struct Queue<T> {
    budget: usize,
    used: usize,
    entries: VecDeque<Entry<T>>,
}

impl<T> Queue<T> {
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            used: 0,
            entries: VecDeque::new(),
        }
    }

    pub fn can_send(&self, line: &str, sync: bool) -> bool {
        let len = line.len() + 1;
        if self.entries.iter().any(|e| e.sync) {
            return false;
        }
        if sync && !self.entries.is_empty() {
            return false;
        }
        self.used + len <= self.budget
    }

    pub fn push(&mut self, line: &str, sync: bool, tag: T) {
        let len = line.len() + 1;
        debug_assert!(self.used + len <= self.budget);
        self.used += len;
        self.entries.push_back(Entry { len, sync, tag });
    }

    pub fn ack(&mut self) -> Option<T> {
        let entry = self.entries.pop_front()?;
        self.used -= entry.len;
        Some(entry.tag)
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.used = 0;
    }

    pub fn used(&self) -> usize {
        self.used
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn tags(&self) -> impl Iterator<Item = &T> {
        self.entries.iter().map(|e| &e.tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_line_and_newline() {
        let mut q = Queue::new(10);
        assert!(q.can_send("G1X1", false));
        q.push("G1X1", false, 1);
        assert_eq!(q.used(), 5);
        assert!(q.can_send("G1X2", false));
        q.push("G1X2", false, 2);
        assert_eq!(q.used(), 10);
        assert!(!q.can_send("", false));
        assert_eq!(q.ack(), Some(1));
        assert_eq!(q.used(), 5);
        assert!(q.can_send("G0X1", false));
        assert!(!q.can_send("G0X10", false));
    }

    #[test]
    fn fills_to_exact_budget() {
        let mut q = Queue::new(127);
        let mut sent = 0;
        while q.can_send("G1X1.000Y2.000", false) {
            q.push("G1X1.000Y2.000", false, ());
            sent += 1;
        }
        assert_eq!(sent, 127 / 15);
        assert!(q.used() <= 127);
    }

    #[test]
    fn sync_lines_wait_for_empty_queue_and_block() {
        let mut q = Queue::new(127);
        q.push("G1X1", false, "a");
        assert!(!q.can_send("$$", true));
        assert_eq!(q.ack(), Some("a"));
        assert!(q.can_send("$$", true));
        q.push("$$", true, "s");
        assert!(!q.can_send("G1X2", false));
        assert_eq!(q.ack(), Some("s"));
        assert!(q.can_send("G1X2", false));
    }

    #[test]
    fn ack_on_empty_and_clear() {
        let mut q: Queue<u8> = Queue::new(127);
        assert_eq!(q.ack(), None);
        q.push("G0", false, 1);
        q.clear();
        assert!(q.is_empty());
        assert_eq!(q.used(), 0);
    }
}
