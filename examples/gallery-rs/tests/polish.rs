#[allow(dead_code)]
#[path = "../src/main.rs"]
mod gallery;

use aluminium_testkit::polish::{check_layout, mount, Preset};
use gallery::{Destination, Gallery};

#[test]
fn polish_dump() {
    for d in Destination::ALL {
        let t = std::time::Instant::now();
        let content = move || {
            let g = Gallery::new();
            g.selection.set(Some(d));
            gallery::page(g, d)
        };
        let l = mount(Preset::MacOS, (960.0, 640.0), content);
        let m = t.elapsed();
        let v = check_layout(&l);
        println!("{d:?}: mount {m:?} check {:?} violations {}", t.elapsed() - m, v.len());
        let vis = l.nodes.iter().filter(|n| n.visible).count();
        let tagged = l.nodes.iter().filter(|n| !n.tags.is_empty()).count();
        let texts: Vec<_> = l.nodes.iter().filter(|n| n.visible && n.kind == aluminium::WidgetKind::Label).map(|n| n.text.clone()).take(6).collect();
        println!("   nodes {} visible {vis} tagged {tagged} {texts:?}", l.nodes.len());
        for x in v.iter().take(8) {
            println!("   {x}");
        }
    }
}
