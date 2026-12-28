use rikka_android_binder::{Binder, Call, Error, Object, Reader, Result, Writer};

use crate::table::{Cell, Table};
use crate::window;

const INTERFACE: &str = "android.content.IBulkCursor";
const GET_WINDOW: u32 = 1;
const DEACTIVATE: u32 = 2;
const REQUERY: u32 = 3;
const ON_MOVE: u32 = 4;
const GET_EXTRAS: u32 = 5;
const RESPOND: u32 = 6;
const CLOSE: u32 = 7;

struct Cursor(Table);

impl Object for Cursor {
    fn descriptor(&self) -> &str {
        INTERFACE
    }

    fn transact(&self, mut call: Call) -> Result<Writer> {
        call.data.interface()?;
        let mut answer = Writer::new();
        answer.status(None);
        match call.code {
            GET_WINDOW => {
                let start = usize::try_from(call.data.i32()?).unwrap_or(0);
                answer.i32(1);
                window::write(&mut answer, &self.0.rows, self.0.columns.len(), start);
            }
            REQUERY => {
                answer.i32(self.0.rows.len() as i32);
                no_bundle(&mut answer);
            }
            GET_EXTRAS | RESPOND => no_bundle(&mut answer),
            DEACTIVATE | ON_MOVE | CLOSE => {}
            code => return Err(Error::UnknownTransaction(code)),
        }
        Ok(answer)
    }
}

fn no_bundle(answer: &mut Writer) {
    answer.i32(-1);
}

/// Hands a table over, together with its first rows.
pub(crate) fn write(parcel: &mut Writer, table: Table) {
    let columns = table.columns.clone();
    let rows = table.rows.clone();
    parcel.binder(Some(&Binder::new(Cursor(table))));
    parcel.list(&columns, |parcel, name| parcel.string(name));
    parcel.i32(0);
    parcel.i32(rows.len() as i32);
    parcel.i32(1);
    window::write(parcel, &rows, columns.len(), 0);
}

/// Reads a whole table, however many calls it takes.
pub(crate) fn read(parcel: &mut Reader) -> Result<Table> {
    let cursor = parcel.binder()?.ok_or(Error::Parcel)?;
    let columns = parcel.list(|parcel| parcel.string())?;
    let _wants_moves = parcel.bool()?;
    let count = parcel.u32()? as usize;
    let mut rows = match parcel.bool()? {
        true => window::read(parcel)?,
        false => Vec::new(),
    };
    while rows.len() < count {
        let more = fetch(&cursor, rows.len())?;
        if more.is_empty() {
            break;
        }
        rows.extend(more);
    }
    let closed = cursor.call(CLOSE, Writer::for_interface(INTERFACE));
    if let Err(error) = closed {
        tracing::debug!(%error, "failed to close a table");
    }
    Ok(Table { columns, rows })
}

fn fetch(cursor: &Binder, start: usize) -> Result<Vec<Vec<Cell>>> {
    let mut data = Writer::for_interface(INTERFACE);
    data.i32(start as i32);
    let mut answer = cursor.call(GET_WINDOW, data)?;
    answer.status()?;
    match answer.bool()? {
        true => window::read(&mut answer),
        false => Ok(Vec::new()),
    }
}
