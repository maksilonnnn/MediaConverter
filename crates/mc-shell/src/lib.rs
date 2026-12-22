//! MediaConverter Explorer COM server (`MediaConverterShell.dll`, Plan B).
//!
//! Exports a minimal per-user in-process COM server:
//! - `DllGetClassObject` for `SHELL_HANDLER_CLSID`
//! - `DllCanUnloadNow` (returns `S_OK` only when no objects and no server locks remain)
//! - `IClassFactory` whose `CreateInstance` returns the root `IExplorerCommand`
//!
//! All actual work lives in `mc_win::com_handler`; this crate only provides the
//! DLL entry points, lifetime accounting and class factory.

use mc_win::com_handler::{create_root_command, live_object_count};
use mc_win::registry::SHELL_HANDLER_CLSID_U128;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::core::{implement, Ref, Result, GUID, HRESULT, IUnknown};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows_core::Interface;

static SERVER_LOCKS: AtomicIsize = AtomicIsize::new(0);
static FACTORY_OBJECTS: AtomicIsize = AtomicIsize::new(0);

struct FactoryToken;

impl FactoryToken {
    fn new() -> Self {
        FACTORY_OBJECTS.fetch_add(1, Ordering::SeqCst);
        FactoryToken
    }
}

impl Drop for FactoryToken {
    fn drop(&mut self) {
        FACTORY_OBJECTS.fetch_sub(1, Ordering::SeqCst);
    }
}

#[implement(IClassFactory)]
struct ClassFactory {
    _token: FactoryToken,
}

impl IClassFactory_Impl for ClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> Result<()> {
        if !punkouter.is_null() {
            return Err(windows::core::Error::from_hresult(CLASS_E_NOAGGREGATION));
        }
        if riid.is_null() || ppvobject.is_null() {
            return Err(windows::core::Error::from_hresult(E_POINTER));
        }
        unsafe {
            *ppvobject = std::ptr::null_mut();
        }
        let root = create_root_command();
        let hr = unsafe { root.query(riid, ppvobject) };
        hr.ok()
    }

    fn LockServer(&self, flock: windows::core::BOOL) -> Result<()> {
        if flock.as_bool() {
            SERVER_LOCKS.fetch_add(1, Ordering::SeqCst);
        } else {
            // Never let the counter go negative if a caller misbalances LockServer.
            let _ = SERVER_LOCKS.try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                Some((v - 1).max(0))
            });
        }
        Ok(())
    }
}

/// Returns the current lock-server count (for diagnostics/tests).
pub fn server_lock_count() -> isize {
    SERVER_LOCKS.load(Ordering::SeqCst)
}

/// Returns the number of live class factory objects (for diagnostics/tests).
pub fn factory_object_count() -> isize {
    FACTORY_OBJECTS.load(Ordering::SeqCst)
}

/// COM class object factory entry point.
///
/// # Safety
/// `rclsid`, `riid` and `ppv` must be valid pointers as required by COM. The DLL
/// verifies null pointers defensively.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    *ppv = std::ptr::null_mut();
    if rclsid.is_null() || riid.is_null() {
        return E_POINTER;
    }
    let our_clsid = GUID::from_u128(SHELL_HANDLER_CLSID_U128);
    if *rclsid != our_clsid {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = ClassFactory {
        _token: FactoryToken::new(),
    }
    .into();
    let out = &mut *ppv;
    let hr = factory.query(riid, out as *mut *mut c_void);
    if hr.is_ok() {
        S_OK
    } else {
        hr
    }
}

/// COM unload check: `S_OK` only if there are no live objects, factories or locks.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if live_object_count() == 0
        && FACTORY_OBJECTS.load(Ordering::SeqCst) == 0
        && SERVER_LOCKS.load(Ordering::SeqCst) == 0
    {
        S_OK
    } else {
        S_FALSE
    }
}

/// Optional diagnostic helper for `rundll32`/test harnesses: returns `S_OK` when the
/// server reports itself unloadable.
#[no_mangle]
pub extern "system" fn MediaConverterCanUnloadNow() -> HRESULT {
    DllCanUnloadNow()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::IClassFactory;
    use windows::Win32::UI::Shell::{IEnumExplorerCommand, IExplorerCommand};

    /// These tests inspect process-wide COM object counters, so they must not run
    /// concurrently with each other.
    static COUNTER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn clsid() -> GUID {
        GUID::from_u128(SHELL_HANDLER_CLSID_U128)
    }

    #[test]
    fn factory_creation_query_and_lifetime() {
        let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(DllCanUnloadNow(), S_OK);
        let mut raw: *mut c_void = std::ptr::null_mut();
        let riid = IClassFactory::IID;
        let hr = unsafe { DllGetClassObject(&clsid(), &riid, &mut raw) };
        assert_eq!(hr, S_OK);
        assert!(!raw.is_null());
        assert_eq!(factory_object_count(), 1);
        assert_eq!(DllCanUnloadNow(), S_FALSE);

        // DllGetClassObject returned one owned reference.
        let factory: IClassFactory = unsafe { IClassFactory::from_raw(raw) };
        let root: IExplorerCommand = unsafe { factory.CreateInstance(None::<&IUnknown>) }.unwrap();
        assert!(live_object_count() > 0);
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        assert_eq!(unsafe { root.GetFlags() }.unwrap(), 1);

        // Unsupported IID yields E_NOINTERFACE through QueryInterface.
        let wrong: windows_core::Result<IEnumExplorerCommand> =
            unsafe { factory.CreateInstance(None::<&IUnknown>) };
        assert!(wrong.is_err());

        // Non-null outer is rejected with CLASS_E_NOAGGREGATION.
        let outer: IUnknown = root.cast().unwrap();
        let agg: windows_core::Result<IExplorerCommand> =
            unsafe { factory.CreateInstance(Some(&outer)) };
        assert!(agg.is_err());
        drop(outer);

        // LockServer accounting.
        unsafe {
            factory.LockServer(true).unwrap();
        }
        assert_eq!(server_lock_count(), 1);
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        unsafe {
            factory.LockServer(false).unwrap();
        }
        assert_eq!(server_lock_count(), 0);

        drop(root);
        drop(factory);
        assert_eq!(factory_object_count(), 0);
        assert_eq!(live_object_count(), 0);
        assert_eq!(DllCanUnloadNow(), S_OK);
    }

    #[test]
    fn enum_subcommands_next_returns_command_objects() {
        let _guard = COUNTER_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let factory = create_factory_for_tests();
        let root: IExplorerCommand = unsafe { factory.CreateInstance(None::<&IUnknown>) }.unwrap();
        let flags = unsafe { root.GetFlags() }.unwrap();
        assert_eq!(
            flags & windows::Win32::UI::Shell::ECF_HASSUBCOMMANDS.0 as u32,
            windows::Win32::UI::Shell::ECF_HASSUBCOMMANDS.0 as u32
        );
        let enumerator = unsafe { root.EnumSubCommands() }.unwrap();
        let mut batch_commands: [Option<IExplorerCommand>; 4] = std::array::from_fn(|_| None);
        // 16 entries in total: four full batches of four return S_OK.
        for batch in 0..4 {
            let mut fetched = 0u32;
            let hr = unsafe { enumerator.Next(&mut batch_commands, Some(&mut fetched)) };
            assert_eq!(hr, S_OK, "batch {batch}");
            assert_eq!(fetched, 4, "batch {batch}");
            assert!(batch_commands.iter().all(Option::is_some), "batch {batch}");
            // The caller owns the returned references and releases them before
            // reusing the output buffer for the next call.
            for slot in &mut batch_commands {
                *slot = None;
            }
        }
        // Exhausted: S_FALSE, zero fetched, output slots untouched.
        let mut commands: [Option<IExplorerCommand>; 4] = std::array::from_fn(|_| None);
        let mut fetched = 99u32;
        let hr = unsafe { enumerator.Next(&mut commands, Some(&mut fetched)) };
        assert_eq!(hr, S_FALSE);
        assert_eq!(fetched, 0);
        assert!(commands.iter().all(Option::is_none));
        drop(commands);
        drop(batch_commands);
        drop(enumerator);
        drop(root);
        drop(factory);
    }

    fn create_factory_for_tests() -> IClassFactory {
        unsafe {
            let mut raw: *mut c_void = std::ptr::null_mut();
            let riid = IClassFactory::IID;
            let hr = DllGetClassObject(&clsid(), &riid, &mut raw);
            assert_eq!(hr, S_OK);
            IClassFactory::from_raw(raw)
        }
    }

    #[test]
    fn unknown_clsid_rejected() {
        let mut raw: *mut c_void = std::ptr::null_mut();
        let bogus = GUID::from_u128(0x1234);
        let riid = IClassFactory::IID;
        let hr = unsafe { DllGetClassObject(&bogus, &riid, &mut raw) };
        assert_eq!(hr, CLASS_E_CLASSNOTAVAILABLE);
        assert!(raw.is_null());
    }

    #[test]
    fn null_pointers_rejected() {
        let mut raw: *mut c_void = std::ptr::null_mut();
        let hr = unsafe { DllGetClassObject(std::ptr::null(), &IClassFactory::IID, &mut raw) };
        assert_eq!(hr, E_POINTER);
        let hr = unsafe { DllGetClassObject(&clsid(), std::ptr::null(), &mut raw) };
        assert_eq!(hr, E_POINTER);
        let hr = unsafe { DllGetClassObject(&clsid(), &IClassFactory::IID, std::ptr::null_mut()) };
        assert_eq!(hr, E_POINTER);
    }
}
