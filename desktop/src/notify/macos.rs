//! macOS: its notification centre, for an app in a bundle. The user is asked
//! the first time.

use std::sync::{Mutex, MutexGuard, PoisonError};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread};
use objc2_foundation::{NSArray, NSBundle, NSError, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
    UNNotificationDefaultActionIdentifier, UNNotificationDismissActionIdentifier,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use super::{denied, failed, Asked, Tell, Told};
use crate::modules::{Failure, Settle};

/// One shown, by its key, with the names of its buttons.
struct Shown {
    key: String,
    id: i64,
    names: Vec<String>,
}

static SHOWN: Mutex<Vec<Shown>> = Mutex::new(Vec::new());
static TELL: Mutex<Option<Tell>> = Mutex::new(None);

fn shown() -> MutexGuard<'static, Vec<Shown>> {
    SHOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "OrbitNotificationDelegate"]
    struct Delegate;

    // SAFETY: it adds nothing to NSObject's.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the methods have the signatures that the framework documents.
    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// The app is in front: shown all the same.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let action = response.actionIdentifier();
            let key = response.notification().request().identifier().to_string();
            told(&key, &action);
            done.call(());
        }
    }
);

fn told(key: &str, action: &NSString) {
    let mut all = shown();
    let Some(at) = all.iter().position(|one| one.key == key) else {
        return;
    };
    let one = all.remove(at);
    drop(all);
    // SAFETY: constants of the framework.
    let (itself, dismissed) = unsafe {
        (
            UNNotificationDefaultActionIdentifier,
            UNNotificationDismissActionIdentifier,
        )
    };
    let what = if action == itself {
        Told::Clicked
    } else if action == dismissed {
        Told::Closed
    } else {
        let chosen = action.to_string().parse::<usize>().ok();
        let name = chosen.and_then(|at| one.names.get(at).cloned());
        name.map_or(Told::Clicked, Told::Chose)
    };
    let tell = TELL.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(tell) = tell {
        tell(one.id, what);
    }
}

/// None outside a bundle, where the framework stops the program.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

pub struct System;

impl System {
    pub fn new(tell: Tell) -> Result<System, String> {
        *TELL.lock().unwrap_or_else(PoisonError::into_inner) = Some(tell);
        if let Some(center) = center() {
            // SAFETY: NSObject's init, on an object just allocated.
            let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // The centre does not keep it, and lasts as long as the app.
            std::mem::forget(delegate);
        }
        Ok(System)
    }

    pub fn show(&self, asked: Asked, settle: Settle) {
        let Some(center) = center() else {
            return settle(Err(Failure::new(
                "E_ORBIT_NOTIFICATIONS_UNAVAILABLE",
                "macOS shows the notifications of a packaged app only",
            )));
        };
        // Called once, though a block could be more.
        let once = Mutex::new(Some((asked, settle)));
        let answered = RcBlock::new(move |granted: Bool, _why: *mut NSError| {
            let taken = once.lock().unwrap_or_else(PoisonError::into_inner).take();
            let Some((asked, settle)) = taken else {
                return;
            };
            if granted.as_bool() {
                add(&asked, settle);
            } else {
                settle(Err(denied()));
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &answered,
        );
    }

    pub fn close(&self, key: String) {
        shown().retain(|one| one.key != key);
        if let Some(center) = center() {
            let keys = NSArray::from_retained_slice(&[NSString::from_str(&key)]);
            center.removeDeliveredNotificationsWithIdentifiers(&keys);
        }
    }
}

/// They stay: a click opens the app.
pub const fn leave() {}

fn add(asked: &Asked, settle: Settle) {
    let Some(center) = center() else { return };
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(&asked.title));
    content.setBody(&NSString::from_str(&asked.body));
    if !asked.silent {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    // Its buttons are those of its category, and a dismissal is told.
    let buttons: Vec<_> = asked
        .actions
        .iter()
        .enumerate()
        .map(|(at, (_, label))| {
            UNNotificationAction::actionWithIdentifier_title_options(
                &NSString::from_str(&at.to_string()),
                &NSString::from_str(label),
                UNNotificationActionOptions::empty(),
            )
        })
        .collect();
    let labels: Vec<_> = asked
        .actions
        .iter()
        .map(|(_, label)| label.as_str())
        .collect();
    let name = NSString::from_str(&format!("orbit {}", labels.join("\n")));
    content.setCategoryIdentifier(&name);
    let category = UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
        &name,
        &NSArray::from_retained_slice(&buttons),
        &NSArray::new(),
        UNNotificationCategoryOptions::CustomDismissAction,
    );
    categories(&center, category);
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&asked.key),
        &content,
        None,
    );
    let mut all = shown();
    all.retain(|one| one.key != asked.key);
    all.push(Shown {
        key: asked.key.clone(),
        id: asked.id,
        names: asked.actions.iter().map(|(name, _)| name.clone()).collect(),
    });
    drop(all);
    let once = Mutex::new(Some(settle));
    let added = RcBlock::new(move |why: *mut NSError| {
        let settle = once.lock().unwrap_or_else(PoisonError::into_inner).take();
        // SAFETY: null, or an error that lives through the call.
        let why = unsafe { why.as_ref() };
        if let Some(settle) = settle {
            settle(match why {
                None => Ok(serde_json::Value::Null),
                Some(why) => Err(failed(why.localizedDescription())),
            });
        }
    });
    center.addNotificationRequest_withCompletionHandler(&request, Some(&added));
}

/// The centre takes all of them at once: each new one with those before.
fn categories(center: &UNUserNotificationCenter, one: Retained<UNNotificationCategory>) {
    struct Known(Vec<Retained<UNNotificationCategory>>);
    // SAFETY: categories never change, and Apple says they cross threads.
    unsafe impl Send for Known {}
    static KNOWN: Mutex<Known> = Mutex::new(Known(Vec::new()));
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let name = one.identifier();
    if known.0.iter().any(|other| other.identifier() == name) {
        return;
    }
    known.0.push(one);
    center.setNotificationCategories(&NSSet::from_retained_slice(&known.0));
}
