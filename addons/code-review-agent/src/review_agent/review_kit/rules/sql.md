---
paths: *.sql, *Mapper.xml, *Dao.xml, *DAO.xml, */mapper/*.xml, */mappers/*.xml, */sqlmap/*.xml
---
- MyBatis `${}` with a value that comes from a caller; `#{}` binds and is fine.
  For a column name or sort order, look for an allow-list.
- Dynamic SQL whose conditions can all be absent, so that an `UPDATE`,
  `DELETE` or `SELECT` loses its `WHERE`; an `IN` list that can be empty.
- `= NULL`, `NOT IN` over a nullable column, and a `LEFT JOIN` turned into an
  inner join by a condition in `WHERE`.
- A tenant, owner or soft-delete filter that the sibling queries have and this
  one lacks.
- Mapper ids, parameter names, result columns and types that do not match the
  interface or the entity.
- Queries that cannot use an index (a function on the column, an implicit
  type conversion, a leading `%`), and results without a limit or a stable
  order for paging.
- Migrations that drop or narrow data, add `NOT NULL` without a default, lock
  a large table, or need code deployed in a certain order.
