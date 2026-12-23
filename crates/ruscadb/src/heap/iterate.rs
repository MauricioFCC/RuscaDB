use super::*;

/// Recorre el heap completo en streaming, sin materializar las filas.
pub(crate) fn heap_for_each<F>(
    database: &mut Database,
    table: &crate::catalog::TableDef,
    mut visit: F,
) -> Result<(), RuscaError>
where
    F: FnMut(RowLocator, Record) -> Result<bool, RuscaError>,
{
    for raw in &table.pages {
        if !for_each_page_row(database, PageId(*raw), &mut visit)? {
            break;
        }
    }
    Ok(())
}

/// Recorre el heap reanudando desde `start` (exclusivo).
pub(crate) fn heap_for_each_from<F>(
    database: &mut Database,
    table: &crate::catalog::TableDef,
    start: Option<RowLocator>,
    mut visit: F,
) -> Result<(), RuscaError>
where
    F: FnMut(RowLocator, Record) -> Result<bool, RuscaError>,
{
    let Some((start_page, start_slot)) = start else {
        return heap_for_each(database, table, visit);
    };
    let Some(position) = table.pages.iter().position(|page| *page == start_page.0) else {
        return Ok(());
    };
    for (index, raw) in table.pages.iter().enumerate().skip(position) {
        let page_id = PageId(*raw);
        let skip = if index == position {
            start_slot.saturating_add(1)
        } else {
            0
        };
        if !for_each_page_row_from(database, page_id, skip, &mut visit)? {
            break;
        }
    }
    Ok(())
}
