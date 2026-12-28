use std::io::{self, Write};

use serde::{Serialize, Serializer};

use crate::printer::Report;
use crate::table::Table;


pub(crate) struct Listed<T, const N: usize> {
    pub(crate) header: [&'static str; N],
    pub(crate) items: Vec<T>,
    pub(crate) cells: fn(&T) -> [String; N],
}

impl<T: Serialize, const N: usize> Serialize for Listed<T, N> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.items.serialize(serializer)
    }
}

impl<T: Serialize, const N: usize> Report for Listed<T, N> {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let mut table = Table::new(self.header);
        for item in &self.items {
            table.row((self.cells)(item));
        }
        table.write(out)
    }
}
