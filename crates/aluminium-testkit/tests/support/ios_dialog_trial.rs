//! Trial: what UIKit does with the text field of an alert, and what a page's
//! prompts look like at every step.

use super::*;
use objc2::{class, MainThreadMarker};
use objc2_foundation::NSRect;
use objc2_ui_kit::{
    UIAlertAction, UIAlertActionStyle, UIAlertController, UIAlertControllerStyle, UIWindow,
};

fn set_size(window: &UIWindow, (width, height): (f64, f64)) {
    eprintln!("STEP resize {width} x {height}");
    let mut frame: NSRect = window.frame();
    frame.size.width = width;
    frame.size.height = height;
    window.setFrame(frame);
}

#[repr(transparent)]
struct NoBlock(*const std::ffi::c_void);
// SAFETY: a null block.
unsafe impl objc2::Encode for NoBlock {
    const ENCODING: objc2::Encoding = objc2::Encoding::Block;
}

const WIDE: (f64, f64) = (844.0, 390.0);
const TALL: (f64, f64) = (400.0, 500.0);

/// A `UIAlertController` of UIKit's own with a text field and nothing of ours,
/// and one thing that happens to its window. Each in a process of its own: one
/// that ends here has an exception in the console.
pub fn trigger(part: &str) {
    watch_collections();
    let mtm = MainThreadMarker::new().unwrap();
    let mut page = Page::open(&site("127.0.0.1"));
    let window = page.driver.view(page.id).unwrap().window().unwrap();
    let wait = |page: &mut Page, ms: u64| {
        let end = Instant::now() + Duration::from_millis(ms);
        page.driver.pump_until(WAIT, |_| Instant::now() > end);
    };
    let show = |page: &mut Page| {
        eprintln!("STEP show");
        let alert = UIAlertController::alertControllerWithTitle_message_preferredStyle(
            Some(&NSString::from_str("Title")),
            Some(&NSString::from_str("Message")),
            UIAlertControllerStyle::Alert,
            mtm,
        );
        alert.addTextFieldWithConfigurationHandler(None);
        for title in ["OK", "Cancel", OFFER] {
            alert.addAction(&UIAlertAction::actionWithTitle_style_handler(
                Some(&NSString::from_str(title)),
                UIAlertActionStyle::Default,
                None,
                mtm,
            ));
        }
        let root = window.rootViewController().unwrap();
        root.presentViewController_animated_completion(&alert, true, None);
        let arrived = page.driver.pump_until(WAIT, |_| !alert.isBeingPresented());
        assert!(arrived, "not presented");
        wait(page, 700);
        alert
    };
    let close = |animated| {
        eprintln!("STEP close, animated: {animated}");
        let root = window.rootViewController().unwrap();
        root.dismissViewControllerAnimated_completion(animated, None);
    };
    let turn = |orientation: usize| {
        eprintln!("STEP turn {orientation}");
        // SAFETY: UIKit's methods from iOS 16 on, with a mask of
        // orientations.
        unsafe {
            let scene = window.windowScene().unwrap();
            let to: Retained<AnyObject> = msg_send![
                msg_send![class!(UIWindowSceneGeometryPreferencesIOS), alloc],
                initWithInterfaceOrientations: orientation
            ];
            let _: () = msg_send![&scene, requestGeometryUpdateWithPreferences: &*to,
                errorHandler: NoBlock(std::ptr::null())];
        }
    };
    match part {
        // Someone resizes the window while the alert is up.
        "alert-open" => {
            set_size(&window, WIDE);
            show(&mut page);
            set_size(&window, TALL);
            wait(&mut page, 700);
            set_size(&window, WIDE);
            wait(&mut page, 700);
        }
        // Or just as it goes away.
        "alert-closing" | "alert-closing-at-once" => {
            for size in [WIDE, TALL, WIDE] {
                show(&mut page);
                close(part == "alert-closing");
                set_size(&window, size);
                wait(&mut page, 700);
            }
        }
        // Or while there is none.
        "alert-between" => {
            for size in [WIDE, TALL, WIDE] {
                set_size(&window, size);
                wait(&mut page, 1500);
                show(&mut page);
                close(true);
                wait(&mut page, 1500);
            }
        }
        // The device is turned: UIKit resizes the window itself.
        "alert-turned" => {
            let scene = window.windowScene().unwrap();
            window.setFrame(scene.screen().bounds());
            show(&mut page);
            for orientation in [1 << 3, 1 << 1, 1 << 3] {
                turn(orientation);
                wait(&mut page, 1500);
                let size = window.bounds().size;
                eprintln!(
                    "STEP turned: the window is {} x {}",
                    size.width, size.height
                );
            }
        }
        _ => panic!("no part {part:?}"),
    }
    eprintln!("STEP over");
}

/// Trial: what lays out collection views, UIKit's own included: each new
/// (frame, delegate, views above it) goes to the console, and so to the log.
fn watch_collections() {
    use objc2::runtime::{Imp, Sel};
    use objc2::{class, sel};
    type Layout = unsafe extern "C-unwind" fn(&AnyObject, Sel);
    static OLD: std::sync::OnceLock<Imp> = std::sync::OnceLock::new();
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    fn name(object: Option<&AnyObject>) -> String {
        object.map_or("none".into(), |o| {
            format!("{}", o.class().name().to_string_lossy())
        })
    }
    unsafe extern "C-unwind" fn layout(this: &AnyObject, sel: Sel) {
        let mut chain = String::new();
        unsafe {
            let size: objc2_foundation::NSRect = msg_send![this, bounds];
            let content: objc2_foundation::NSSize = msg_send![this, contentSize];
            let delegate: Option<Retained<AnyObject>> = msg_send![this, delegate];
            let mut at: Option<Retained<AnyObject>> = msg_send![this, superview];
            while let Some(view) = at {
                chain += &format!(" < {}", name(Some(&view)));
                at = msg_send![&view, superview];
            }
            let line = format!(
                "COLLECTION {this:p} {}x{} content {}x{} delegate {}{chain}",
                size.size.width,
                size.size.height,
                content.width,
                content.height,
                name(delegate.as_deref())
            );
            let mut last = LAST.lock().unwrap();
            if *last != line {
                eprintln!("{line}");
                *last = line;
            }
            drop(last);
            let old: Layout = std::mem::transmute(*OLD.get().unwrap());
            old(this, sel);
        }
    }
    let class = class!(UICollectionView);
    let method = class.instance_method(sel!(layoutSubviews)).unwrap();
    OLD.set(method.implementation()).ok();
    // SAFETY: the same signature, and it calls the old one.
    unsafe {
        method.set_implementation(std::mem::transmute::<Layout, Imp>(layout));
    }
}

/// Trial: the prompts of the checks below, without stopping at a failure. For
/// each, when it arrived, when each place that says who asks came into sight
/// and whether it left it again, and, if one is not, every place on the way.
pub fn probe(file: &str, part: &str) {
    watch_collections();
    let mut log = std::fs::File::options()
        .create(true)
        .append(true)
        .open(file)
        .unwrap();
    let (mut page, keyboard) = page_and_keyboard(&site("127.0.0.1"));
    let sizes = [(400.0, 500.0), (844.0, 390.0), (400.0, 700.0)];
    if part == "sizes" {
        // Those of the check, and others a page can make hard to lay out.
        for (size, text) in [
            (0, "'word '.repeat(1000)"),
            (1, r"'line\n'.repeat(1000)"),
            (0, r"'line\n'.repeat(1000)"),
            (1, "'word '.repeat(1000)"),
            (1, "'Short'"),
            (1, r"'\n'.repeat(3000)"),
            (1, "'\u{5b57}'.repeat(3000)"),
            (1, "'\u{0e20}\u{0e32}\u{0e29}\u{0e32}'.repeat(1000)"),
            (1, r"'x\u0300\u0301\u0302\u0303'.repeat(1000)"),
            (1, "'\u{1f469}\u{200d}\u{1f467}'.repeat(1000)"),
        ] {
            probe_one(&mut page, &mut log, keyboard, sizes[size], text, "");
        }
        return;
    }
    let [a, b, c, d] = [("a", 63), ("b", 63), ("c", 63), ("d", 61)].map(|(x, n)| x.repeat(n));
    let long = format!("https://{a}.{b}.{c}.{d}");
    let many = format!("https://{}evil.test", "bank.example.".repeat(18));
    for large in [false, true] {
        // SAFETY: UIKit's constants.
        page.set_text_size(unsafe {
            match large {
                true => UIContentSizeCategoryAccessibilityLarge,
                false => UIContentSizeCategoryLarge,
            }
        });
        for address in [
            "https://evilabank.example",
            "https://evil-firstbank.example",
            "https://[2001:db8:1234:5678:9abc:def0:1111:2222]:8443",
            &long,
            &many,
        ] {
            page.become_page_of(address);
            for size in sizes {
                let short: String = address.chars().take(30).collect();
                let what = format!(" for {short}, large: {large}");
                let text = r"'line\n'.repeat(1000)";
                probe_one(&mut page, &mut log, keyboard, size, text, &what);
            }
        }
    }
}

fn probe_one(
    page: &mut Page,
    log: &mut std::fs::File,
    keyboard: f32,
    (width, height): (f32, f32),
    text: &str,
    what: &str,
) {
    eprintln!("STEP resize {width} x {height}");
    page.driver.resize_window(WINDOW, width, height).unwrap();
    page.driver.move_window(WINDOW, keyboard + 200.0 - height);
    eprintln!("STEP ask");
    let started = Instant::now();
    let ms = || started.elapsed().as_millis();
    page.ask(&format!("prompt({text}, 'text')"));
    let asked = ms();
    eprintln!("STEP asked");
    let mut trace: Vec<(u128, Option<PageDialogPlaces>)> = Vec::new();
    let mut arrived = None;
    let (mut who, mut all) = ((None, None), (None, None));
    let mut looked: Option<Instant> = None;
    page.driver.pump_until(WAIT + WAIT, |d| {
        if looked.is_some_and(|at| at.elapsed() < LOOK) {
            return false;
        }
        let now = ms();
        let places = d.page_dialog_places(WINDOW);
        let note = |(first, lost): &mut (Option<u128>, Option<u128>), seen: bool| {
            if seen {
                first.get_or_insert(now);
            } else if first.is_some() {
                lost.get_or_insert(now);
            }
        };
        let there = arrived.is_some() && d.keyboard_top(WINDOW).is_some();
        if there {
            note(
                &mut who,
                d.page_dialog_origin_in_sight(WINDOW) == Some(true),
            );
            note(&mut all, is_usable(d));
        }
        if trace.last().is_none_or(|(_, last)| *last != places) {
            trace.push((now, places));
        }
        if arrived.is_none() && d.page_dialog_arrived(WINDOW) {
            arrived = Some(now);
        }
        looked = Some(Instant::now());
        // For UIKit's second pass, and longer for what does not come.
        arrived.is_some_and(|at| now > at + if all.0.is_some() { 1500 } else { 4000 })
    });
    let sight = |(first, lost): (Option<u128>, Option<u128>)| match (first, lost) {
        (None, _) => "NEVER".to_owned(),
        (Some(first), None) => format!("{first} ms"),
        (Some(first), Some(lost)) => format!("{first} ms, GONE at {lost} ms"),
    };
    writeln!(
        log,
        "PROBE {text} at {width} x {height}{what}: asked in {asked} ms, arrived {arrived:?} ms; \
         who asks in sight {}; and the field with the focus and the buttons {}",
        sight(who),
        sight(all)
    )
    .unwrap();
    let kept = if all.0.is_some() && all.1.is_none() {
        trace.len() - 1
    } else {
        0
    };
    for (at, places) in &trace[kept..] {
        let places = places.as_ref().map(|places| places.to_string());
        writeln!(log, "  {at:5} ms {}", places.unwrap_or_default()).unwrap();
    }
    writeln!(log, "  answering").unwrap();
    assert_eq!(page.answer("OK", None), "text");
    writeln!(log, "  answered").unwrap();
    page.wait_uncovered();
}
