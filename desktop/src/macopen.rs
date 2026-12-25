//! On a Mac, a double-clicked file is not on the command line: the system
//! tells the app that runs, just started or not. So it does of a click in the
//! Dock.

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{NSArray, NSURL};

use crate::opened;
use crate::window::{post, Post};

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "OrbitAppDelegate"]
    struct Delegate;

    // SAFETY: it adds nothing to NSObject's.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the method has the signature that AppKit documents.
    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(application:openURLs:))]
        fn open(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            let files = urls.iter().filter(|url| url.isFileURL());
            let paths = files.filter_map(|url| url.path());
            opened::add(paths.map(|path| path.to_string().into()).collect());
            post(Post::Raise(0));
        }

        /// Its icon in the Dock was clicked: the window may be closed (tray.rs).
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _app: &NSApplication, any: bool) -> bool {
            if !any {
                post(Post::Raise(0));
            }
            true
        }
    }
);

/// Once winit has made the application, and before it runs. The application
/// does not keep its delegate: the caller does.
pub fn listen() -> Option<Retained<NSObject>> {
    let main = MainThreadMarker::new()?;
    // SAFETY: NSObject's init, on an object just allocated.
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(main), init] };
    NSApplication::sharedApplication(main).setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    Some(Retained::into_super(delegate))
}
