use comfy_table::{ContentArrangement, LineStyle, Table, TableStyle};

pub(crate) fn table(headers: &[&str]) -> Table {
    let mut table = Table::new();
    table
        .load_style(TableStyle::new().header_separator(LineStyle::none().fill('-').junction(' ')))
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_width(80)
        .set_header(headers.to_vec());
    table
}
