//! Reverse dependency paths from Cargo.lock, including inactive optional dependencies.
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
struct Lock {
    package: Vec<Package>,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    source: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}
struct Graph {
    packages: Vec<Package>,
    parents: Vec<Vec<usize>>,
}

impl Graph {
    fn parse(text: &str) -> Result<Self, String> {
        let lock: Lock =
            toml::from_str(text).map_err(|error| format!("Cannot read Cargo.lock: {error}"))?;
        let mut names = BTreeMap::<&str, Vec<usize>>::new();
        for (index, package) in lock.package.iter().enumerate() {
            names.entry(&package.name).or_default().push(index);
        }
        let mut parents = vec![Vec::new(); lock.package.len()];
        for (parent, package) in lock.package.iter().enumerate() {
            for reference in &package.dependencies {
                let mut parts = reference.split_whitespace();
                let name = parts
                    .next()
                    .ok_or("Empty Cargo.lock dependency reference")?;
                let version = parts.next();
                let source = parts
                    .next()
                    .map(|text| text.trim_start_matches('(').trim_end_matches(')'));
                let matches = names
                    .get(name)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|index| {
                        lock.package.get(*index).is_some_and(|package| {
                            version.is_none_or(|v| v == package.version)
                                && source.is_none_or(|s| Some(s) == package.source.as_deref())
                        })
                    })
                    .collect::<Vec<_>>();
                let [child] = matches.as_slice() else {
                    return Err(format!(
                        "Unresolved or ambiguous Cargo.lock dependency: {reference}"
                    ));
                };
                parents
                    .get_mut(*child)
                    .ok_or("Invalid dependency index")?
                    .push(parent);
            }
        }
        for users in &mut parents {
            users.sort_unstable();
            users.dedup();
        }
        Ok(Self {
            packages: lock.package,
            parents,
        })
    }
    fn label(&self, index: usize) -> Result<String, String> {
        let package = self.packages.get(index).ok_or("Invalid package index")?;
        let duplicate = self
            .packages
            .iter()
            .filter(|p| p.name == package.name && p.version == package.version)
            .count()
            > 1;
        Ok(format!(
            "{}@{}{}",
            package.name,
            package.version,
            if duplicate {
                format!(" ({})", package.source.as_deref().unwrap_or("local"))
            } else {
                String::new()
            }
        ))
    }
    fn paths(
        &self,
        index: usize,
        chain: &mut BTreeSet<usize>,
        depth: usize,
        output: &mut Vec<String>,
    ) -> Result<(), String> {
        if output.len() >= 1000 {
            return Ok(());
        }
        let prefix = "  ".repeat(depth);
        if chain.contains(&index) {
            output.push(format!("{prefix}+- {} (cycle)", self.label(index)?));
            return Ok(());
        }
        output.push(format!(
            "{prefix}{}{}",
            if depth == 0 { "" } else { "+- " },
            self.label(index)?
        ));
        if depth >= 48 {
            output.push(format!("{prefix}   ... depth limit reached"));
            return Ok(());
        }
        chain.insert(index);
        for parent in self.parents.get(index).ok_or("Invalid parent index")? {
            self.paths(*parent, chain, depth.saturating_add(1), output)?;
        }
        chain.remove(&index);
        Ok(())
    }
}

pub fn query(lock: &str, name: &str, versions: &str) -> Result<String, String> {
    let graph = Graph::parse(lock)?;
    let requested = versions
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect::<BTreeSet<_>>();
    let targets = graph
        .packages
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            p.name == name && (requested.is_empty() || requested.contains(p.version.as_str()))
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if targets.is_empty() {
        return Err(format!(
            "{name}@{versions} is not present in Cargo.lock. Scan the project again."
        ));
    }
    let mut lines=vec!["Cargo.lock dependency graph (includes optional and platform-specific dependencies; this does not confirm they are enabled in the current build).".into(),"The packages below each entry depend on that entry.".into(),String::new()];
    for index in targets {
        graph.paths(index, &mut BTreeSet::new(), 0, &mut lines)?;
    }
    if lines.len() >= 1000 {
        lines.push("... output truncated after 1000 lines".into());
    }
    Ok(lines.join("\n"))
}
