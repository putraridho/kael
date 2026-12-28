//! Statements that take the data out of a database, and which databases may lose theirs.

/// Names of what is there to be thrown away.
const FOR_TESTS: &[&str] = &["test", "tests", "testing", "tmp", "temp", "scratch", "ci", "e2e"];

/// Whether `name`, of a database, a file or a container, says that it is for tests.
pub(in super::super) fn is_for_tests(name: &str) -> bool {
    !name.contains(char::is_whitespace) && name.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).any(|word| FOR_TESTS.contains(&word))
}

/// Whether `text`, a statement or code with statements in it, deletes tables, a database or every
/// row of a table. A statement begins at the start, or after `;`, a line's end or a quote: what a
/// value or a sentence says in the middle is no statement.
pub(super) fn wipes_data(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    if !["drop", "truncate", "delete", "remove"].iter().any(|word| text.contains(word)) {
        return false;
    }
    let squeezed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if ["dropdatabase(", ".drop()", "deletemany({})", ".remove({})"].iter().any(|call| squeezed.contains(call)) {
        return true;
    }
    let starts = std::iter::once(0).chain(text.match_indices([';', '\n', '\'', '"', '`']).map(|(at, _)| at + 1));
    starts.take(MAX_STATEMENTS).any(|start| {
        let rest = &text[start..];
        let end = rest.char_indices().take(MAX_STATEMENT).find(|(_, c)| *c == ';').map(|(at, _)| at).unwrap_or_else(|| rest.char_indices().nth(MAX_STATEMENT).map_or(rest.len(), |(at, _)| at));
        let without_remarks = rest[..end].lines().flat_map(|line| line.split("--").next().unwrap_or_default().split_whitespace());
        let words: Vec<&str> = without_remarks.take(MAX_WORDS).collect();
        match words.as_slice() {
            ["drop", "database" | "schema", rest @ ..] => {
                let name = rest.iter().find(|word| !matches!(**word, "if" | "exists"));
                name.is_some_and(|name| !is_for_tests(name))
            }
            ["drop", "table" | "tables" | "keyspace" | "owned" | "collection", _, ..] => true,
            ["truncate", _, ..] => true,
            ["delete", "from", _, ..] => !words.contains(&"where"),
            _ => false,
        }
    })
}

/// So much of it is read: a dump of a database can come in here.
const MAX_STATEMENTS: usize = 20_000;
const MAX_STATEMENT: usize = 2_000;
const MAX_WORDS: usize = 200;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_statement_counts_and_a_mention_does_not() {
        for text in ["drop table users", "begin; DROP  TABLE users", "select 1;\ntruncate users", "delete from a", "delete from \"a\"", "db.users.deleteMany( {} )", "execute('drop schema public')", "drop database if exists app", "delete from a -- where"] {
            assert!(wipes_data(text), "{text}");
        }
        for text in ["select 1", "delete from a where id = 1", "delete from \"a\" where id = 1", "insert into notes values ('never drop table users')", "select * from a where last_truncate is null", "drop database if exists app_test", "drop index i"] {
            assert!(!wipes_data(text), "{text}");
        }
    }
}
