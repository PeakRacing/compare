use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use windows::{
    Win32::{
        Foundation::{E_FAIL, ERROR_NOT_SUPPORTED},
        System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
            IBindCtx,
        },
        UI::Shell::{
            FOF_ALLOWUNDO, FOF_NO_UI, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation,
            IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
            SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    },
    core::{Error, HRESULT, HSTRING, PCWSTR, Ref, Result, implement},
};

const UNAVAILABLE: &str = "Windows cannot move this item to the Recycle Bin";

pub(super) fn recycle(path: &Path) -> std::result::Result<(), String> {
    let path = path
        .to_str()
        .and_then(ccmp_io::ordinary_windows_path)
        .ok_or(UNAVAILABLE)?;
    let path = HSTRING::from(path.as_ref());
    let outcome = Arc::new(RecycleOutcome::default());
    let sink: IFileOperationProgressSink = RecycleOnly(Arc::clone(&outcome)).into();

    let result = move_to_recycle_bin(PCWSTR(path.as_ptr()), &sink);
    if outcome.rejected.load(Ordering::Relaxed) {
        return Err(UNAVAILABLE.into());
    }
    if result.map_err(|error| error.to_string())? {
        return Err("Windows canceled the Recycle Bin operation".into());
    }
    if !outcome.recycled.load(Ordering::Relaxed) {
        return Err("Windows did not confirm a Recycle Bin item".into());
    }
    Ok(())
}

fn move_to_recycle_bin(path: PCWSTR, sink: &IFileOperationProgressSink) -> Result<bool> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // Balances this function's successful COM initialization.
            unsafe { CoUninitialize() };
        }
    }

    // The operation, Shell item and callback live through PerformOperations.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let item: IShellItem = SHCreateItemFromParsingName(path, None::<&IBindCtx>)?;
        let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        operation.SetOperationFlags(FOF_NO_UI | FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE)?;
        operation.DeleteItem(&item, sink)?;
        operation.PerformOperations()?;
        Ok(operation.GetAnyOperationsAborted()?.as_bool())
    }
}

#[derive(Default)]
struct RecycleOutcome {
    rejected: AtomicBool,
    recycled: AtomicBool,
}

#[implement(IFileOperationProgressSink)]
struct RecycleOnly(Arc<RecycleOutcome>);

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
        // Some Windows environments drop the recycle flag despite a successful
        // SetOperationFlags call. Cancel before the Shell touches the source.
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.0.rejected.store(true, Ordering::Relaxed);
            return Err(Error::new(ERROR_NOT_SUPPORTED.to_hresult(), UNAVAILABLE));
        }
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        result: HRESULT,
        created: Ref<IShellItem>,
    ) -> Result<()> {
        result.ok()?;
        if created.is_null() {
            return Err(Error::new(E_FAIL, "No Recycle Bin item was created"));
        }
        self.0.recycled.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }

    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }

    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }

    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }

    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }

    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }

    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }

    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }

    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }

    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }

    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }

    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_the_shells_permanent_delete_before_it_starts() {
        let outcome = Arc::new(RecycleOutcome::default());
        let sink: IFileOperationProgressSink = RecycleOnly(Arc::clone(&outcome)).into();
        let result = unsafe { sink.PreDeleteItem(0x202, None::<&IShellItem>) };
        assert_eq!(result.unwrap_err().code(), ERROR_NOT_SUPPORTED.to_hresult());
        assert!(outcome.rejected.load(Ordering::Relaxed));

        let outcome = Arc::new(RecycleOutcome::default());
        let sink: IFileOperationProgressSink = RecycleOnly(Arc::clone(&outcome)).into();
        unsafe { sink.PreDeleteItem(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32, None::<&IShellItem>) }
            .unwrap();
        assert!(!outcome.rejected.load(Ordering::Relaxed));
    }
}
