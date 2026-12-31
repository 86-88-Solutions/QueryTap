//! Rules on SQL Server syntax: each fires on one form and stays quiet on a close one.

use super::*;

const T: Dialect = Dialect::SqlServer;

fn runtime() -> Runtime {
    Runtime {
        dialect: T,
        ..Runtime::default()
    }
}

fn all_rules() -> Rules {
    Rules {
        inlined_literals: true,
        ..Rules::default()
    }
}

fn issues(sql: &str, runtime: &Runtime) -> Vec<Issue> {
    Detector::new(all_rules())
        .check_with(1, 0, 10, sql, runtime)
        .issues
}

fn fires(rule: Rule, sql: &str) -> bool {
    issues(sql, &runtime()).iter().any(|i| i.rule == rule)
}

#[track_caller]
fn check(rule: Rule, hits: &[&str], quiet: &[&str]) {
    for sql in hits {
        assert!(fires(rule, sql), "{rule:?} should fire: {sql}");
        let set_up = format!("SET NOCOUNT ON; {sql}");
        assert!(fires(rule, &set_up), "{rule:?} should fire: {set_up}");
        let no_semicolon = format!("SET NOCOUNT ON\n{sql}");
        assert!(fires(rule, &no_semicolon), "{rule:?}: {no_semicolon}");
    }
    for sql in quiet {
        // A statement that does not parse is quiet for the wrong reason.
        assert!(!T.parse(sql).is_empty(), "does not parse: {sql}");
        assert!(!fires(rule, sql), "{rule:?} should stay quiet: {sql}");
    }
}

#[test]
fn groups_names_strings_and_parameters() {
    let shape = "select top(?) [Id] from [dbo].[Orders] where [Name] = ? and x in (?) and y = ?";
    for sql in [
        "SELECT TOP(1) [Id] FROM [dbo].[Orders] WHERE [Name] = N'al' AND x IN (1, 2) AND y = 0xFF",
        "select top (@n) [Id] from [dbo].[Orders] where [Name] = @p0 and x in (@p1, @p2) -- a\n and y = @p3",
    ] {
        assert_eq!(fingerprint_as(sql, T), shape);
    }
    assert_eq!(
        fingerprint_as("EXEC dbo.find @Id = 5, @name = @name, @n = N'x'", T),
        "exec dbo.find @id = ?, @name = ?, @n = ?"
    );
    assert_eq!(
        fingerprint_as("select @@ROWCOUNT, [odd name]", T),
        "select @@rowcount, [odd name]"
    );
}

#[test]
fn select_star() {
    check(
        Rule::SelectStar,
        &[
            "select * from [Orders]",
            "select o.* from [dbo].[Orders] o with (nolock) where o.id = @id",
            "select * from t option (maxdop 1, recompile)",
        ],
        &[
            "select top (10) * from [Orders] order by id",
            "select * from t order by id offset @skip rows fetch next @take rows only",
            "select [Id] from [Orders]",
        ],
    );
    let found = issues("select * from t", &runtime());
    assert_eq!(
        found[0].detail,
        "Selects every column with no TOP or FETCH."
    );
}

#[test]
fn write_without_where() {
    check(
        Rule::WriteWithoutWhere,
        &[
            "update [Orders] set [Total] = 0",
            "update [o] set [o].[a] = @p from [Orders] as [o]",
            "delete from [Orders]",
            "delete [Orders]",
            "delete from [o] from [Orders] as [o]",
            "delete [o] from [Orders] as [o] where 1 = 1",
        ],
        &[
            "update [Orders] set [Total] = 0 output 1 where [Id] = @p1",
            "update o set o.a = 1 from orders o join batch b on b.id = o.id",
            "delete from [o] from [Orders] as [o] where [o].[Id] = @p",
            "delete [Orders] where [Id] = 1",
            "delete o from orders o inner join batch b on b.id = o.id",
            "delete top (1000) from [Orders]",
            "update top (10) percent [Orders] set a = 1",
            "with b as (select top (100) * from t order by id) delete from b",
        ],
    );
}

#[test]
fn leading_wildcard_like() {
    check(
        Rule::LeadingWildcardLike,
        &[
            "select a from t where n like N'%x'",
            "select a from t where n like '%' + @q + '%'",
        ],
        &[
            "select a from t where n like N'x%'",
            "select a from t where n like @q + '%'",
            "select a from t where n like @q escape N'\\'",
        ],
    );
}

#[test]
fn limit_without_order() {
    check(
        Rule::LimitWithoutOrder,
        &[
            "select top 5 a from t",
            "select distinct top(@n) a from t",
            "select a from t order by (select 1) offset @s rows fetch next @n rows only",
            "select a from t cross apply (select top 1 b from u where u.id = t.id) x",
        ],
        &[
            "select top 5 a from t order by a",
            "select a from t order by a offset 5 rows fetch next 5 rows only",
            "select a from t",
        ],
    );
    let found = issues("select top 5 a from t", &runtime());
    assert!(found[0].detail.starts_with("TOP or FETCH with no ORDER BY"));
}

#[test]
fn deep_offset() {
    check(
        Rule::DeepOffset,
        &["select a from t order by a offset 20000 rows fetch next @n rows only"],
        &[
            "select a from t order by a offset 100 rows fetch next 10 rows only",
            "select a from t order by a offset @s rows fetch next @n rows only",
        ],
    );
}

#[test]
fn large_in_list() {
    let list = |n: usize, item: &str| vec![item; n].join(",");
    let long = format!("select a from t where id in ({})", list(200, "1"));
    let names: Vec<_> = (0..1000).map(|i| format!("@p{i}")).collect();
    let many = format!("insert into t values ({})", names.join(","));
    let same = format!("insert into t values ({})", list(1000, "@p"));
    check(
        Rule::LargeInList,
        &[&long, &many],
        &[&same, "select a from t where id in (@p0, @p1)"],
    );
    let found = issues(&long, &runtime());
    assert!(
        found
            .iter()
            .any(|i| i.detail.contains("table-valued parameter"))
    );
}

#[test]
fn order_by_random() {
    check(
        Rule::OrderByRandom,
        &["select top 1 a from t order by newid()"],
        &[
            "select top 1 a from t order by a",
            "select newid() from t order by a",
        ],
    );
}

#[test]
fn cartesian_join() {
    check(
        Rule::CartesianJoin,
        &["select a from [t], [u]", "select a from t cross join u"],
        &[
            "select a from t join u with (nolock) on u.id = t.id",
            "select a from t cross apply string_split(t.tags, ',')",
            "select a from t, u where t.id = u.id",
        ],
    );
}

#[test]
fn not_in_subquery() {
    check(
        Rule::NotInSubquery,
        &["select a from [t] where [id] not in (select [id] from [u])"],
        &["select a from [t] where [id] not in (@p0, @p1)"],
    );
}

#[test]
fn inlined_literals() {
    check(
        Rule::InlinedLiterals,
        &[
            "select a from t where [id] = 42",
            "select a from t where [n] = N'bob'",
        ],
        &["select a from t where [id] = @id and [on] = cast(1 as bit)"],
    );
}

#[test]
fn unbounded_result() {
    let big = Runtime {
        rows: Some(1_000_000),
        ..runtime()
    };
    let fires = |sql| {
        issues(sql, &big)
            .iter()
            .any(|i| i.rule == Rule::UnboundedResult)
    };
    assert!(fires("set nocount on; select a from t"));
    assert!(!fires("select top (1000000) a from t order by a"));
}

fn repeat(rule: Rule, runtime: &Runtime, sql: impl Fn(u64) -> String) -> bool {
    let mut d = Detector::new(all_rules());
    (0..20).any(|i| {
        d.check_with(1, i, 10, &sql(i), runtime)
            .issues
            .iter()
            .any(|i| i.rule == rule)
    })
}

#[test]
fn repeated_queries() {
    let r = runtime();
    let by_id = |i| format!("SET NOCOUNT ON;\nSELECT a FROM [t] WHERE [id] = {i}");
    assert!(repeat(Rule::NPlusOne, &r, by_id));
    assert!(!repeat(Rule::RepeatedQuery, &r, by_id));
    assert!(!repeat(Rule::NPlusOne, &r, |i| format!(
        "SET NOCOUNT ON;\nINSERT INTO [t] SELECT {i} FROM [u]"
    )));

    let same = |sql: &'static str| move |_| sql.to_owned();
    let read = "declare @x int = (select 1) select a from t where id = @x";
    assert!(repeat(Rule::RepeatedQuery, &r, same(read)));
    assert!(!repeat(
        Rule::RepeatedQuery,
        &r,
        same("delete t where id = 1")
    ));

    let count = same("select count_big(*) from [dbo].[Orders] with (nolock)");
    assert!(repeat(Rule::RepeatedCount, &r, count));
    let filtered = same("select count(*) from [Orders] where a = @p");
    assert!(!repeat(Rule::RepeatedCount, &r, filtered));

    let parsed = Runtime {
        parsed: true,
        ..runtime()
    };
    assert!(repeat(Rule::RepeatedPrepare, &parsed, same(read)));
    assert!(!repeat(Rule::RepeatedPrepare, &r, same(read)));
}

#[test]
fn error_numbers_depend_on_the_engine() {
    let detail = |dialect, code: &str| {
        let runtime = Runtime {
            error_code: Some(code.into()),
            dialect,
            ..Runtime::default()
        };
        issues("update t set a = 1 where id = 1", &runtime)
            .into_iter()
            .find(|i| i.rule == Rule::LockConflict)
            .map(|i| i.detail)
    };
    assert!(detail(T, "1205").unwrap().starts_with("Deadlock"));
    assert!(detail(T, "1222").unwrap().starts_with("Lock timeout"));
    assert!(detail(T, "3960").unwrap().starts_with("Serialization"));
    assert_eq!(detail(T, "2627"), None);
    assert!(
        detail(Dialect::MySql, "1205")
            .unwrap()
            .starts_with("Lock timeout")
    );
    assert_eq!(detail(Dialect::Postgres, "1205"), None);
}

#[test]
fn exclusions_match_bracketed_tables() {
    assert_eq!(
        tables(
            "set nocount on; delete from [o] from [dbo].[Orders] as [o]",
            T
        ),
        ["dbo.orders"]
    );
}
