//! 按名字模糊匹配：`usc` 能找到 `UserServiceController`，词首、连续、大小写一致的更靠前。

const NONE: i32 = i32::MIN / 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub score: i32,
    /// 匹配到的字符位置（UTF-16 码元）。
    pub positions: Vec<u32>,
}

/// 事先处理好的查询串。空白不参与匹配。
pub struct Pattern {
    lower: Vec<char>,
    exact: Vec<char>,
}

fn low(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
}

fn word_start(prev: Option<char>, c: char) -> bool {
    match prev {
        None => true,
        Some(p) => !p.is_alphanumeric() && c.is_alphanumeric() || p.is_lowercase() && c.is_uppercase() || !p.is_numeric() && c.is_numeric(),
    }
}

impl Pattern {
    pub fn new(q: &str) -> Self {
        let exact: Vec<char> = q.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\\' { '/' } else { c }).collect();
        Self { lower: exact.iter().map(|c| low(*c)).collect(), exact }
    }
    pub fn is_empty(&self) -> bool {
        self.lower.is_empty()
    }
    pub fn has_slash(&self) -> bool {
        self.lower.contains(&'/')
    }

    pub fn matches(&self, text: &str) -> Option<Hit> {
        let n = self.lower.len();
        // 绝大多数名字在这里就排除了，不必分配内存。
        let mut want = self.lower.iter();
        let mut next = want.next();
        for c in text.chars() {
            if next.is_some_and(|w| *w == low(c)) {
                next = want.next();
            }
        }
        if n == 0 || next.is_some() {
            return None;
        }
        let t: Vec<char> = text.chars().collect();
        let m = t.len();
        // best[i][j]：前 i+1 个字符已匹配且最后一个落在 j 的最高分；from 记录上一个字符落在哪里。
        let mut best = vec![NONE; n * m];
        let mut from = vec![usize::MAX; n * m];
        for i in 0..n {
            // 上一行在 j 之前（不相邻）的最高分及其位置。
            let (mut lead, mut at) = (NONE, usize::MAX);
            for j in i..m {
                if i > 0 && j >= 2 && best[(i - 1) * m + j - 2] > lead {
                    (lead, at) = (best[(i - 1) * m + j - 2], j - 2);
                }
                if low(t[j]) != self.lower[i] {
                    continue;
                }
                let start = word_start(j.checked_sub(1).map(|k| t[k]), t[j]);
                let own = 16 + if j == 0 { 14 } else if start { 10 } else { 0 } + i32::from(t[j] == self.exact[i]);
                let (score, prev) = if i == 0 {
                    // 越靠后开始越不像，封顶以免长路径全是负分。
                    (own - (j as i32).min(12), usize::MAX)
                } else {
                    let near = if j > 0 { best[(i - 1) * m + j - 1] } else { NONE };
                    let (a, b) = (near + own + 9, lead + own - 3);
                    if a > b { (a, j.wrapping_sub(1)) } else { (b, at) }
                };
                if score > NONE / 2 {
                    best[i * m + j] = score;
                    from[i * m + j] = prev;
                }
            }
        }
        let mut j = (0..m).max_by_key(|j| (best[(n - 1) * m + j], std::cmp::Reverse(*j)))?;
        let mut score = best[(n - 1) * m + j];
        if score <= NONE / 2 {
            return None;
        }
        // 剩下没匹配的越少越像；整个相同时远远领先。
        score -= ((m - n) as i32 / 4).min(20);
        if m == n {
            score += 40;
        }
        let mut picked = vec![0; n];
        for i in (0..n).rev() {
            picked[i] = j;
            j = from[i * m + j];
        }
        let mut positions = Vec::with_capacity(n);
        let (mut k, mut u) = (0, 0u32);
        for (j, c) in t.iter().enumerate() {
            if k < n && picked[k] == j {
                positions.push(u);
                k += 1;
            }
            u += c.len_utf16() as u32;
        }
        Some(Hit { score, positions })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(q: &str, names: &[&str]) -> Vec<String> {
        let p = Pattern::new(q);
        let mut v: Vec<_> = names.iter().filter_map(|n| p.matches(n).map(|h| (-h.score, n.to_string()))).collect();
        v.sort();
        v.into_iter().map(|x| x.1).collect()
    }

    #[test]
    fn ranking() {
        assert_eq!(order("usc", &["UserServiceController.java", "musicache.js", "Status.c", "none"])[0], "UserServiceController.java");
        assert_eq!(order("user", &["superuser.ts", "UserDao.java", "user.ts", "u_s_e_r.ts"]), ["user.ts", "UserDao.java", "u_s_e_r.ts", "superuser.ts"]);
        assert_eq!(order("orderser", &["OrderService.java", "order-server.go", "Reorderer.java"]).len(), 2);
        assert_eq!(order("订单", &["订单服务.md", "单订.md"]), ["订单服务.md"]);
    }

    #[test]
    fn positions_are_utf16_and_prefer_word_starts() {
        let at = |q: &str, s: &str| Pattern::new(q).matches(s).unwrap().positions;
        assert_eq!(at("sc", "UserServiceController"), [4, 11]);
        assert_eq!(at("se con", "UserServiceController"), [4, 5, 11, 12, 13]);
        assert_eq!(at("b", "😀b"), [2]);
        assert_eq!(at(r"src\a", "x/src/a.ts"), [2, 3, 4, 5, 6]);
        assert!(Pattern::new("ba").matches("ab").is_none());
    }
}
