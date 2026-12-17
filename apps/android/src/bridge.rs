use crate::runtime::Runtime;
use jni::{
    JNIEnv,
    objects::{JFloatArray, JObject, JString},
    sys::{jboolean, jint, jlong, jstring},
};
use ndk::native_window::NativeWindow;
use serde_json::{Value, json};
use spotilyrics_client::Wake;
use spotilyrics_platform_android::{Media, Monitor};
use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};
thread_local! {
    static APP: RefCell<Option<Runtime>> = const { RefCell::new(None) };
    static NOTIFY: RefCell<Option<Wake>> = const { RefCell::new(None) };
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spotilyrics_local_Native_registerWake(
    env: JNIEnv<'_>,
    _: JObject<'_>,
    callback: JObject<'_>,
) {
    let (Ok(vm), Ok(callback)) = (env.get_java_vm(), env.new_global_ref(callback)) else {
        return;
    };
    NOTIFY.with_borrow_mut(|slot| {
        *slot = Some(Arc::new(move || {
            if let Ok(mut env) = vm.attach_current_thread()
                && env.call_method(&callback, "run", "()V", &[]).is_err()
            {
                let _ = env.exception_clear();
            }
        }));
    });
}

fn handle(
    env: &mut JNIEnv<'_>,
    payload: JString<'_>,
    surface: JObject<'_>,
) -> Result<Vec<Value>, String> {
    let message: String = env.get_string(&payload).map_err(|e| e.to_string())?.into();
    let request: Value = serde_json::from_str(&message).map_err(|e| e.to_string())?;
    let mut window = None;
    if !surface.is_null() && request["type"] == "attach" {
        // SAFETY: called by Native.dispatch(String, Surface?) on the owner
        // thread. from_surface acquires an independent native reference.
        window = unsafe { NativeWindow::from_surface(env.get_raw(), surface.as_raw()) };
    }
    APP.with_borrow_mut(|slot| {
        if request["type"] == "shutdown" {
            NOTIFY.with_borrow_mut(|callback| *callback = None);
            *slot = None;
            return Ok(vec![]);
        }
        if request["type"] == "init" {
            // A cancelled lookup may outlive the activity. Only the owner
            // thread holds a strong reference to its Java callback.
            let wake = NOTIFY.with_borrow(|callback| callback.as_ref().map(Arc::downgrade));
            *slot = Some(Runtime::new(&request, wake));
            return Ok(vec![]);
        }
        let Some(app) = slot.as_mut() else {
            return Ok(vec![]);
        };
        app.handle(&request, window)?;
        Ok(app.drain())
    })
}
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spotilyrics_local_Native_dispatch(
    mut env: JNIEnv<'_>,
    _: JObject<'_>,
    payload: JString<'_>,
    surface: JObject<'_>,
) -> jstring {
    let result = catch_unwind(AssertUnwindSafe(|| handle(&mut env, payload, surface)));
    let response = match result {
        Ok(Ok(v)) if v.is_empty() => return std::ptr::null_mut(),
        Ok(Ok(v)) => Value::Array(v),
        Ok(Err(e)) => json!([{"op":"error","text":e}]),
        Err(_) => {
            APP.with_borrow_mut(|s| *s = None);
            json!([{"op":"error","text":"渲染器已停止，请重新打开"}])
        }
    };
    env.new_string(response.to_string())
        .map(|s| s.into_raw())
        .unwrap_or_default()
}
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spotilyrics_local_Native_sessions(
    mut env: JNIEnv<'_>,
    _: JObject<'_>,
    granted: jboolean,
    state: JString<'_>,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Ok(data) = env.get_string(&state) {
            let snapshot: String = data.into();
            if Media::publish(granted != 0, &snapshot).is_err() {
                let _ = Media::publish(false, "[]");
            }
        }
    }));
}
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spotilyrics_local_Native_samples(
    env: JNIEnv<'_>,
    _: JObject<'_>,
    array: JFloatArray<'_>,
    size: jint,
    rate: jint,
    end_ns: jlong,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut packet = [0.; 2048];
        if (1..=2048).contains(&size) && rate > 0 {
            let dst = &mut packet[..size as usize];
            if env.get_float_array_region(&array, 0, dst).is_ok() {
                Monitor::deliver(dst, rate as u32, end_ns as f64 * 1e-9);
            }
        }
    }));
}
