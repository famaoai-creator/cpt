use scraper::{Html, Node};

pub struct HtmlMarkdown {
    pub markdown: String,
    pub title: Option<String>,
    pub warnings: Vec<String>,
}

fn element_text(element: &scraper::ElementRef<'_>) -> String {
    element.text().collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn inline_html(node: &scraper::ElementRef<'_>, out: &mut String) {
    for child in node.children() {
        match child.value() {
            Node::Text(text) => out.push_str(&text.text),
            Node::Element(el) if matches!(el.name.local.as_ref(), "script" | "style" | "head") => {}
            Node::Element(el) => {
                let child_ref = scraper::ElementRef::wrap(child).unwrap();
                let name = el.name.local.as_ref();
                match name {
                    "br" => out.push('\n'),
                    "strong" | "b" => {
                        out.push_str("**");
                        inline_html(&child_ref, out);
                        out.push_str("**");
                    }
                    "em" | "i" => {
                        out.push('*');
                        inline_html(&child_ref, out);
                        out.push('*');
                    }
                    "code" => {
                        out.push('`');
                        out.push_str(&element_text(&child_ref));
                        out.push('`');
                    }
                    "a" => {
                        let mut text = String::new();
                        inline_html(&child_ref, &mut text);
                        let text = text.trim().to_string();
                        if let Some(href) = el.attr("href") {
                            out.push_str(&format!("[{text}]({href})"));
                        } else {
                            out.push_str(&text);
                        }
                    }
                    _ => inline_html(&child_ref, out),
                }
            }
            _ => {}
        }
    }
}

fn clean_inline(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn table_markdown(table: &scraper::ElementRef<'_>) -> String {
    let mut rows = Vec::new();
    for tr in table.select(&scraper::Selector::parse("tr").unwrap()) {
        let cells: Vec<String> = tr
            .select(&scraper::Selector::parse("th,td").unwrap())
            .map(|cell| {
                let mut text = String::new();
                inline_html(&cell, &mut text);
                clean_inline(&text)
            })
            .collect();
        if !cells.is_empty() {
            rows.push(cells);
        }
    }
    crate::render::markdown_table(&rows)
}

fn block_html(element: &scraper::ElementRef<'_>, out: &mut String) {
    for child in element.children() {
        let Node::Element(el) = child.value() else {
            if let Node::Text(text) = child.value() {
                let text = clean_inline(&text.text);
                if !text.is_empty() {
                    out.push_str(&text);
                    out.push_str("\n\n");
                }
            }
            continue;
        };
        if matches!(el.name.local.as_ref(), "script" | "style" | "head" | "title" | "meta" | "link") {
            continue;
        }
        let child_ref = scraper::ElementRef::wrap(child).unwrap();
        let name = el.name.local.as_ref();
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = &name[1..];
                let mut text = String::new();
                inline_html(&child_ref, &mut text);
                let text = clean_inline(&text);
                if !text.is_empty() {
                    out.push_str(&"#".repeat(level.parse().unwrap_or(1)));
                    out.push(' ');
                    out.push_str(&text);
                    out.push_str("\n\n");
                }
            }
            "p" => {
                let mut text = String::new();
                inline_html(&child_ref, &mut text);
                let text = clean_inline(&text);
                if !text.is_empty() {
                    out.push_str(&text);
                    out.push_str("\n\n");
                }
            }
            "table" => {
                let table = table_markdown(&child_ref);
                if !table.trim().is_empty() {
                    out.push_str(&table);
                    out.push('\n');
                }
            }
            "ul" | "ol" => {
                let ordered = name == "ol";
                for (i, li) in child_ref.select(&scraper::Selector::parse(":scope > li").unwrap()).enumerate() {
                    let mut text = String::new();
                    inline_html(&li, &mut text);
                    let text = clean_inline(&text);
                    if !text.is_empty() {
                        out.push_str(if ordered { format!("{}. ", i + 1) } else { "- ".into() }.as_str());
                        out.push_str(&text);
                        out.push('\n');
                    }
                }
                out.push('\n');
            }
            "pre" => {
                let text = child_ref.text().collect::<String>();
                out.push_str("```\n");
                out.push_str(text.trim_matches('\n'));
                out.push_str("\n```\n\n");
            }
            "blockquote" => {
                let mut inner = String::new();
                block_html(&child_ref, &mut inner);
                for line in inner.trim().lines() {
                    out.push_str("> ");
                    out.push_str(line);
                    out.push('\n');
                }
                out.push('\n');
            }
            "html" | "body" | "main" | "div" | "section" | "article" => block_html(&child_ref, out),
            _ => {
                if child_ref.children().any(|n| matches!(n.value(), Node::Element(_))) {
                    block_html(&child_ref, out);
                } else {
                    let mut text = String::new();
                    inline_html(&child_ref, &mut text);
                    let text = clean_inline(&text);
                    if !text.is_empty() {
                        out.push_str(&text);
                        out.push_str("\n\n");
                    }
                }
            }
        }
    }
}

pub fn html_to_markdown(source: &str) -> HtmlMarkdown {
    let scripts = source.matches("<script").count() + source.matches("<SCRIPT").count();
    let html = Html::parse_document(source);
    let title = html
        .select(&scraper::Selector::parse("title").unwrap())
        .next()
        .map(|t| element_text(&t))
        .filter(|t| !t.is_empty());
    let mut body = String::new();
    if let Some(root) = html.select(&scraper::Selector::parse("body").unwrap()).next() {
        block_html(&root, &mut body);
    } else {
        block_html(&html.root_element(), &mut body);
    }
    body = body
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .replace("\n\n\n", "\n\n")
        .trim()
        .to_string();
    let heading_title = body.lines().find_map(|line| line.strip_prefix("# ").map(str::trim).filter(|x| !x.is_empty()).map(str::to_string));
    let markdown = match (&title, &heading_title) {
        (Some(title), Some(heading)) if title != heading => format!("# {title}\n\n{body}"),
        (Some(title), None) if !body.is_empty() => format!("# {title}\n\n{body}"),
        (Some(title), None) => format!("# {title}"),
        _ => body,
    };
    let mut warnings = Vec::new();
    if scripts > 0 {
        warnings.push(format!("{scripts} <script> block(s) stripped — dynamic content is not rendered"));
    }
    HtmlMarkdown { markdown, title: title.or(heading_title), warnings }
}
