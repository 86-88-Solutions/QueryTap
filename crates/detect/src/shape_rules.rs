use crate::shape::Shapes;
use crate::{Dialect, Issue, Rule, Rules};

/// Whether any rule that needs the parsed query is on.
pub fn wanted(r: &Rules) -> bool {
    r.write_without_where
        || r.leading_wildcard_like
        || r.limit_without_order
        || r.deep_offset
        || r.large_in_list
        || r.order_by_random
        || r.cartesian_join
        || r.not_in_subquery
        || r.inlined_literals
}

/// Issues for the rules that look at the shape of one query.
pub fn check(r: &Rules, s: &Shapes, dialect: Dialect) -> Vec<Issue> {
    let (list, random) = match dialect {
        Dialect::SqlServer => ("a table-valued parameter", "NEWID()"),
        _ => ("= ANY(array)", "random()"),
    };
    let mut out = Vec::new();
    let mut add = |hit: bool, rule: Rule, detail: String| {
        if hit {
            out.push(Issue { rule, detail });
        }
    };
    add(
        r.deep_offset && s.max_offset >= r.deep_offset_rows,
        Rule::DeepOffset,
        format!(
            "OFFSET {} makes the database read and discard that many rows. \
             Page with a keyset (WHERE id > last seen) instead.",
            s.max_offset
        ),
    );
    add(
        r.large_in_list && s.max_in_list >= r.large_in_list_items,
        Rule::LargeInList,
        format!(
            "IN list with {} values, over the {} limit. Use {list} or a join on a temporary table.",
            s.max_in_list, r.large_in_list_items
        ),
    );
    add(
        r.large_in_list && s.params >= r.large_in_list_params,
        Rule::LargeInList,
        format!(
            "{} bind parameters, over the {} limit. Many parameters slow parsing and can hit the driver limit.",
            s.params, r.large_in_list_params
        ),
    );
    add(
        r.order_by_random && s.order_by_random,
        Rule::OrderByRandom,
        format!("ORDER BY {random} sorts every matching row to pick a few."),
    );
    add(
        r.cartesian_join && s.cartesian_join,
        Rule::CartesianJoin,
        "Tables are joined with no join condition, so every row pairs with every row.".into(),
    );
    add(
        r.not_in_subquery && s.not_in_subquery,
        Rule::NotInSubquery,
        "NOT IN with a subquery returns no rows when the subquery yields a NULL.".into(),
    );
    add(
        r.inlined_literals && s.literal_filter,
        Rule::InlinedLiterals,
        "Values are written into the SQL instead of passed as parameters. \
         The database cannot reuse the plan, and unescaped input allows SQL injection."
            .into(),
    );
    out
}
