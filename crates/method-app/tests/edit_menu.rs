//! The Mac's Edit menu while a file window is up (src/filewin.rs): which item
//! has Command-A, in the menu bar itself. Shows nothing: there is no window,
//! and the app is never brought forward. It has its own `main` because a menu
//! can only be made on the main thread.

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_void, CStr, CString};

    type Id = *mut c_void;

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Id;
        fn sel_getName(sel: Id) -> *const c_char;
        fn objc_msgSend();
    }

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}

    fn sel(name: &str) -> Id {
        let c = CString::new(name).unwrap();
        // SAFETY: a NUL-terminated selector name.
        unsafe { sel_registerName(c.as_ptr()) }
    }

    /// A message with no arguments that answers something pointer-sized.
    fn get(to: Id, name: &str) -> Id {
        // SAFETY: every caller's message has this signature.
        unsafe {
            let f: extern "C" fn(Id, Id) -> Id = std::mem::transmute(objc_msgSend as *const ());
            f(to, sel(name))
        }
    }

    fn item_at(menu: Id, i: usize) -> Id {
        // SAFETY: -[NSMenu itemAtIndex:] takes an NSInteger.
        unsafe {
            let f: extern "C" fn(Id, Id, isize) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            f(menu, sel("itemAtIndex:"), i as isize)
        }
    }

    fn text(ns_string: Id) -> String {
        let p = get(ns_string, "UTF8String") as *const c_char;
        // SAFETY: an NSString's UTF8String is NUL-terminated.
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }

    fn items(menu: Id) -> Vec<Id> {
        (0..get(menu, "numberOfItems") as usize)
            .map(|i| item_at(menu, i))
            .collect()
    }

    /// The menu bar's titles, and the action of each Edit item with `key`
    /// (in capitals when Shift is in it).
    fn bar(key: &str) -> (Vec<String>, Vec<String>) {
        // SAFETY: a class AppKit has.
        let class = unsafe { objc_getClass(c"NSApplication".as_ptr()) };
        let main = get(get(class, "sharedApplication"), "mainMenu");
        assert!(!main.is_null(), "no menu bar");
        let subs: Vec<Id> = items(main).into_iter().map(|i| get(i, "submenu")).collect();
        let titles: Vec<String> = subs.iter().map(|m| text(get(*m, "title"))).collect();
        let edit = subs[titles.iter().position(|t| t == "Edit").expect("Edit")];
        let actions = items(edit)
            .into_iter()
            .filter(|i| text(get(*i, "keyEquivalent")) == key)
            .filter(|i| get(*i, "keyEquivalentModifierMask") as usize == 1 << 20)
            // SAFETY: an item with a key has an action.
            .map(|i| unsafe { CStr::from_ptr(sel_getName(get(i, "action"))) })
            .map(|n| n.to_string_lossy().into_owned())
            .collect();
        (titles, actions)
    }

    pub fn run() {
        let app = tauri::test::mock_builder()
            .menu(method_app::menu::build)
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("an app");
        let (titles, ours) = bar("a");
        let undo = bar("z").1;
        assert_eq!((ours.len(), undo.len()), (1, 1));
        assert_ne!(ours, ["selectAll:"], "the app's own Select All");
        for _ in 0..3 {
            // Twice each: the second changes nothing.
            for system in [true, true, false, false] {
                method_app::menu::edit_for_file_window(app.handle(), system).unwrap();
                assert_eq!(bar("a").0, titles, "the menu bar stays in order");
                if system {
                    assert_eq!(bar("a").1, ["selectAll:"]);
                    assert_eq!(bar("z").1, ["undo:"]);
                } else {
                    assert_eq!(bar("a").1, ours);
                    assert_eq!(bar("z").1, undo);
                }
            }
        }
        println!("edit_menu: ok");
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    mac::run();
}
