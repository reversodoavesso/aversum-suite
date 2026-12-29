//! Spreadsheet interchange. Codex formulas are data, never executable Excel formulas.
use super::*;
use calamine::{Data, Reader, Xlsx};

pub fn decode(bytes: &[u8]) -> anyhow::Result<CodexDoc> {
    let mut book = Xlsx::new(std::io::Cursor::new(bytes))?;
    let mut doc = CodexDoc::new("Codex");
    for name in book.sheet_names() {
        let range = book.worksheet_range(&name)?;
        let mut rows = range.rows();
        let Some(header) = rows.next() else { continue };
        let cells = header.iter().map(ToString::to_string).collect::<Vec<_>>();
        let line = sheet::write_delimited(&[cells], '\t', "\n");
        let mut table = sheet::table_from_delimited(&name, &line, '\t');
        for row in rows {
            let mut values = BTreeMap::new();
            for (column, value) in table.columns.iter().zip(row) {
                let v = match value {
                    Data::Empty => continue,
                    Data::Float(f) if f.fract() == 0. && f.abs() < 1e15 => Value::from(*f as i64),
                    Data::Float(f) => Value::from(*f),
                    Data::Int(i) => Value::from(*i),
                    Data::Bool(b) => Value::from(*b),
                    _ => Value::String(value.to_string()),
                };
                values.insert(column.clone(), v);
            }
            table.rows.push(values);
        }
        doc.tables.push(table);
    }
    anyhow::ensure!(!doc.tables.is_empty(), "{}", t!("Nenhuma tabela disponível."));
    Ok(doc)
}

pub fn encode(doc: &CodexDoc) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(!doc.tables.is_empty(), "{}", t!("Nenhuma tabela disponível."));
    let mut book = rust_xlsxwriter::Workbook::new();
    for table in &doc.tables {
        let ws = book.add_worksheet();
        ws.set_name(&table.name)?;
        for (col, name) in table.columns.iter().enumerate() {
            let col = u16::try_from(col)?;
            ws.write_string(0, col, name)?;
            for (index, row) in table.rows.iter().enumerate() {
                let i = u32::try_from(index + 1)?;
                match row.get(name) {
                    Some(Value::Bool(b)) => { ws.write_boolean(i, col, *b)?; }
                    Some(Value::Number(n)) if n.as_f64().is_some_and(|v| v.abs() < 1e15) => {
                        ws.write_number(i, col, n.as_f64().unwrap())?;
                    }
                    Some(Value::String(s)) => { ws.write_string(i, col, s)?; }
                    Some(Value::Null) | None => {}
                    Some(other) => { ws.write_string(i, col, other.to_string())?; }
                }
            }
        }
    }
    Ok(book.save_to_buffer()?)
}

#[test]
fn spreadsheet_types_and_formulas_survive() {
    let mut doc = import_table(b"id,n,active,total\nalpha,12,true,=n*2", ',').unwrap();
    doc.add_table("Extra", vec!["label".into()]);
    let bytes = encode(&doc).unwrap();
    assert_eq!(decode(&bytes).unwrap(), doc);
    assert!(decode(&bytes[..8]).is_err());
}
