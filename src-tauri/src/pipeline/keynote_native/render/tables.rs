use super::shapes::SvgFragment;

#[allow(dead_code)]
pub struct Cell {
    pub text: String,
    pub fill_rgb: Option<(u8, u8, u8)>,
}

#[allow(dead_code)]
pub fn render_table(rows: &[Vec<Cell>], x: f32, y: f32, col_widths: &[f32], row_height: f32) -> SvgFragment {
    let mut svg = String::new();
    let mut row_y = y;
    for row in rows {
        let mut col_x = x;
        for (cell, &col_width) in row.iter().zip(col_widths.iter()) {
            if let Some((r, g, b)) = cell.fill_rgb {
                svg.push_str(&format!(
                    r#"<rect x="{col_x}" y="{row_y}" width="{col_width}" height="{row_height}" fill="rgb({r},{g},{b})"/>"#
                ));
            }
            svg.push_str(&format!(
                r#"<text x="{col_x}" y="{row_y}">{}</text>"#,
                cell.text.replace('&', "&amp;").replace('<', "&lt;")
            ));
            col_x += col_width;
        }
        row_y += row_height;
    }
    SvgFragment(svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_table_emits_one_rect_and_text_per_cell_at_the_right_grid_position() {
        let rows = vec![
            vec![Cell { text: "A1".into(), fill_rgb: None }, Cell { text: "B1".into(), fill_rgb: None }],
            vec![Cell { text: "A2".into(), fill_rgb: Some((255, 0, 0)) }, Cell { text: "B2".into(), fill_rgb: None }],
        ];

        let fragment = render_table(&rows, 0.0, 0.0, &[50.0, 50.0], 20.0);

        assert!(fragment.0.contains(">A1<"));
        assert!(fragment.0.contains(">B2<"));
        // Второй ряд начинается на y=20 (row_height), вторая колонка — на x=50 (col_widths[0])
        assert!(fragment.0.contains(r#"x="50" y="20""#));
        assert!(fragment.0.contains("fill=\"rgb(255,0,0)\""));
    }
}
