//! Middle elision for long paths: the last component stays whole, middle folders fold into "…".

/// A path split for drawing: `dir` (dim, ends in "/" or is empty) and `name` (the last component).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Elided {
    pub dir: String,
    pub name: String,
}

#[cfg(test)]
impl Elided {
    pub fn full(&self) -> String {
        format!("{}{}", self.dir, self.name)
    }
}

/// Fits `parts` into `max_w`, keeping at least `min_tail` folders next to the name.
pub fn elide(parts: &[&str], max_w: f32, measure: &dyn Fn(&str) -> f32, min_tail: usize) -> Elided {
    let Some((name, parents)) = parts.split_last() else {
        return Elided { dir: String::new(), name: String::new() };
    };
    let fits = |dir: &str, name: &str| measure(dir) + measure(name) <= max_w;
    let join = |ps: &[&str]| ps.iter().map(|p| format!("{p}/")).collect::<String>();
    let dir = join(parents);
    if fits(&dir, name) {
        return Elided { dir, name: name.to_string() };
    }
    let n = parents.len();
    let min_tail = min_tail.min(n);
    // Keep the first folder, fold the middle, keep as many trailing folders as fit.
    if n >= 2 && min_tail <= n - 2 {
        for t in (min_tail..=n - 2).rev() {
            let d = format!("{}/…/{}", parents[0], join(&parents[n - t..]));
            if fits(&d, name) {
                return Elided { dir: d, name: name.to_string() };
            }
        }
        // Shorten whichever of the first folder and the name is longer; the other only if that is not enough.
        let tail = join(&parents[n - min_tail..]);
        let first: Vec<char> = parents[0].chars().collect();
        let floor = 12.min(name.chars().count());
        let shrink_name = |d: &str| {
            let shrunk = elide_name(name, &|s| fits(d, s));
            (shrunk.chars().count() >= floor && fits(d, &shrunk)).then_some(shrunk)
        };
        let whole = format!("{}/…/{tail}", parents[0]);
        let first_longer = measure(parents[0]) > measure(name);
        if first_longer {
            for h in (3..first.len().saturating_sub(1)).rev() {
                let d = format!("{}…/…/{tail}", first[..h].iter().collect::<String>());
                if fits(&d, name) {
                    return Elided { dir: d, name: name.to_string() };
                }
            }
        } else if let Some(shrunk) = shrink_name(&whole) {
            return Elided { dir: whole, name: shrunk };
        }
        for h in (3..first.len().saturating_sub(1)).rev() {
            let d = format!("{}…/…/{tail}", first[..h].iter().collect::<String>());
            if let Some(shrunk) = shrink_name(&d) {
                return Elided { dir: d, name: shrunk };
            }
        }
        if first_longer {
            if let Some(shrunk) = shrink_name(&whole) {
                return Elided { dir: whole, name: shrunk };
            }
        }
    }
    // Last resort: drop the first folder too.
    if n >= 1 {
        for t in (min_tail..=n).rev() {
            let d = format!("…/{}", join(&parents[n - t..]));
            if fits(&d, name) {
                return Elided { dir: d, name: name.to_string() };
            }
        }
    }
    let d = if n >= 1 { "…/".to_string() } else { String::new() };
    Elided { name: elide_name(name, &|s| measure(&d) + measure(s) <= max_w), dir: d }
}

/// Shortens a single component to its start and extension: `pack-ed610b4f…09781d6e.pack`.
fn elide_name(name: &str, fits: &dyn Fn(&str) -> bool) -> String {
    let chars: Vec<char> = name.chars().collect();
    let ext_len = match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 9 => name[i..].chars().count(),
        _ => 0,
    };
    let stem = &chars[..chars.len() - ext_len];
    let ext: String = chars[stem.len()..].iter().collect();
    for h in (1..stem.len()).rev() {
        for t in (0..=h.min(8).min(stem.len() - h)).rev() {
            let s = format!("{}…{}{ext}", stem[..h].iter().collect::<String>(), stem[stem.len() - t..].iter().collect::<String>());
            if fits(&s) {
                return s;
            }
        }
    }
    format!("{}…{ext}", stem.first().copied().unwrap_or('…'))
}

/// Elides every row, then gives rows whose elided text collides with a different path more of their tail.
pub fn elide_all(rows: &[Vec<&str>], max_w: f32, measure: &dyn Fn(&str) -> f32) -> Vec<Elided> {
    let mut out: Vec<Elided> = rows.iter().map(|r| elide(r, max_w, measure, 0)).collect();
    for tail in 1..rows.iter().map(|r| r.len()).max().unwrap_or(0) {
        let mut changed = false;
        for i in 0..rows.len() {
            let clash = (0..rows.len()).any(|j| j != i && out[j] == out[i] && rows[j] != rows[i]);
            if clash && rows[i].len() > tail {
                let e = elide(&rows[i], max_w, measure, tail);
                changed |= e != out[i];
                out[i] = e;
            }
        }
        if !changed {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> f32 {
        s.chars().count() as f32
    }

    #[test]
    fn fits_as_is() {
        let e = elide(&["a", "b", "c.txt"], 20.0, &chars, 0);
        assert_eq!((e.dir.as_str(), e.name.as_str()), ("a/b/", "c.txt"));
    }

    #[test]
    fn folds_middle_keeping_name_whole() {
        let parts = ["Deep-Live-Cam", "venv", "lib", "python3.11", "tensorflow", "libtensorflow_cc.2.dylib"];
        let e = elide(&parts, 51.0, &chars, 0);
        assert_eq!(e.name, "libtensorflow_cc.2.dylib");
        assert_eq!(e.dir, "Deep-Live-Cam/…/tensorflow/");
        assert!(e.full().chars().count() <= 51);
    }

    #[test]
    fn long_name_keeps_start_and_extension() {
        let parts = ["turing", "x", "pack", "pack-ed610b4f47670b3c09781d6e.pack"];
        let e = elide(&parts, 28.0, &chars, 0);
        assert!(e.name.starts_with("pack-ed") && e.name.ends_with(".pack") && e.name.contains('…'), "{e:?}");
        assert!(e.full().chars().count() <= 28, "{e:?}");
    }

    #[test]
    fn collisions_keep_more_tail() {
        let a = vec!["mocku", ".worktrees", "codex-117", "app"];
        let b = vec!["mocku", ".worktrees", "codex-118", "app"];
        let plain = elide_all(&[vec!["mocku", "x", "app"]], 12.0, &chars);
        assert_eq!(plain[0].name, "app");
        let out = elide_all(&[a, b], 22.0, &chars);
        assert_ne!(out[0], out[1]);
        assert!(out[0].dir.contains("codex-117") && out[1].dir.contains("codex-118"), "{out:?}");
    }

    #[test]
    fn identical_paths_do_not_loop() {
        let a = vec!["x", "y", "long-file-name.txt"];
        let out = elide_all(&[a.clone(), a], 10.0, &chars);
        assert_eq!(out[0], out[1]);
    }

    #[test]
    fn empty_and_single() {
        assert_eq!(elide(&[], 5.0, &chars, 0), Elided { dir: String::new(), name: String::new() });
        let e = elide(&["abcdefghij.rs"], 8.0, &chars, 0);
        assert_eq!(e.dir, "");
        assert!(e.name.ends_with(".rs") && e.name.contains('…') && e.name.chars().count() <= 8, "{e:?}");
        assert_eq!(elide(&["ab"], 8.0, &chars, 0).name, "ab");
    }

    const PACK: &str = "pack-ed610b4f47670b3c435f7fba46ed203509781d6e.pack";

    #[test]
    fn keeps_first_folder_before_parent() {
        let parts = ["turing-smart-screen-python", ".git", "objects", "pack", PACK];
        let e = elide(&parts, 80.0, &chars, 0);
        assert_eq!((e.dir.as_str(), e.name.as_str()), ("turing-smart-screen-python/…/", PACK));
    }

    #[test]
    fn elides_first_folder_when_name_cannot_shrink_enough() {
        let parts = ["turing-smart-screen-python", ".git", "objects", "pack", PACK];
        let e = elide(&parts, 38.0, &chars, 0);
        assert!(e.dir.starts_with("turing-sm") && e.dir.contains('…') && e.dir.ends_with("/…/"), "{e:?}");
        assert!(e.name.contains('…') && e.name.chars().count() >= 12, "{e:?}");
        assert!(e.full().chars().count() <= 38, "{e:?}");
    }

    #[test]
    fn shortens_long_hash_name_before_project_folder() {
        let parts = ["turing-smart-screen-python", ".git", "objects", "pack", PACK];
        let e = elide(&parts, 70.0, &chars, 0);
        assert_eq!(e.dir, "turing-smart-screen-python/…/");
        assert!(e.name.starts_with("pack-ed610b4f") && e.name.ends_with(".pack") && e.name.contains('…'), "{e:?}");
        assert!(e.full().chars().count() <= 70, "{e:?}");
    }

    #[test]
    fn keeps_short_first_folder_whole_when_name_is_long() {
        let parts = ["mocku", ".worktrees", "codex-116-generation-guards"];
        let e = elide(&parts, 34.0, &chars, 0);
        assert_eq!(e.dir, "mocku/…/");
        assert!(e.name.starts_with("codex-116") && e.name.contains('…'), "{e:?}");
        assert!(e.full().chars().count() <= 34, "{e:?}");
    }

    #[test]
    fn keeps_project_when_name_must_shrink() {
        let parts = ["mocku", ".worktrees", "codex-134-per-ref-live-resolution"];
        let e = elide(&parts, 36.0, &chars, 0);
        assert!(e.dir.starts_with("mocku/"), "{e:?}");
        assert!(e.full().chars().count() <= 36, "{e:?}");
    }

    #[test]
    fn collision_adds_parent_after_first() {
        let a = vec!["mocku", ".worktrees", "codex-117", "app"];
        let b = vec!["mocku", ".worktrees", "codex-118", "app"];
        let out = elide_all(&[a, b], 22.0, &chars);
        assert_eq!(out[0].dir, "mocku/…/codex-117/");
        assert_eq!(out[1].dir, "mocku/…/codex-118/");
    }
}
