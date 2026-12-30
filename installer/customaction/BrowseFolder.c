/* Native Windows folder picker custom action for the Microphone Utilities MSI UI.
 *
 * The stock WixUI_InstallDir "Change..." button opens the legacy folder-tree
 * dialog (SHBrowseForFolder). This immediate MSI custom action opens the
 * modern File Explorer folder picker (IFileOpenDialog with FOS_PICKFOLDERS)
 * instead and writes the chosen folder to the directory property named by
 * WIXUI_INSTALLDIR (INSTALLFOLDER in this project), matching how the stock
 * WixUI_InstallDir browse dialog and WixUIValidatePath use that property.
 *
 * The dialog supports Quick Access, the address bar, and creating a new folder
 * directly inside the picker window.
 *
 * IFileOpenDialog needs a single-threaded apartment (STA). Windows Installer
 * can call immediate custom actions on an MTA thread (RPC_E_CHANGED_MODE), so
 * the dialog always runs on a dedicated STA worker thread.
 */

#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <msi.h>
#include <msiquery.h>
#include <shobjidl.h>

typedef struct PickerThreadData
{
    WCHAR current[32768];
    WCHAR selected[32768];
    DWORD selected_length;
} PickerThreadData;

static void ShowFolderDialog(PickerThreadData* data)
{
    HRESULT hr = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (FAILED(hr))
    {
        return;
    }

    IFileOpenDialog* dialog = NULL;
    hr = CoCreateInstance(&CLSID_FileOpenDialog, NULL, CLSCTX_INPROC_SERVER,
                          &IID_IFileOpenDialog, (void**)&dialog);
    if (SUCCEEDED(hr) && dialog != NULL)
    {
        FILEOPENDIALOGOPTIONS options = 0;
        if (SUCCEEDED(dialog->lpVtbl->GetOptions(dialog, &options)))
        {
            dialog->lpVtbl->SetOptions(dialog, options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM |
                                                   FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR);
        }
        dialog->lpVtbl->SetTitle(dialog, L"Select the installation folder");
        dialog->lpVtbl->SetOkButtonLabel(dialog, L"Select folder");

        if (data->current[0] != L'\0')
        {
            IShellItem* folder = NULL;
            if (SUCCEEDED(SHCreateItemFromParsingName(data->current, NULL, &IID_IShellItem, (void**)&folder)) &&
                folder != NULL)
            {
                dialog->lpVtbl->SetFolder(dialog, folder);
                folder->lpVtbl->Release(folder);
            }
        }

        hr = dialog->lpVtbl->Show(dialog, GetForegroundWindow());
        if (SUCCEEDED(hr))
        {
            IShellItem* result = NULL;
            if (SUCCEEDED(dialog->lpVtbl->GetResult(dialog, &result)) && result != NULL)
            {
                PWSTR path = NULL;
                if (SUCCEEDED(result->lpVtbl->GetDisplayName(result, SIGDN_FILESYSPATH, &path)) && path != NULL)
                {
                    lstrcpynW(data->selected, path,
                              (int)(sizeof(data->selected) / sizeof(data->selected[0])));
                    data->selected_length = (DWORD)lstrlenW(data->selected);
                    CoTaskMemFree(path);
                }
                result->lpVtbl->Release(result);
            }
        }

        dialog->lpVtbl->Release(dialog);
    }

    CoUninitialize();
}

static DWORD WINAPI PickerThreadProc(LPVOID parameter)
{
    ShowFolderDialog((PickerThreadData*)parameter);
    return 0;
}

__declspec(dllexport) UINT __stdcall MuBrowseForFolder(MSIHANDLE hInstall)
{
    /* WIXUI_INSTALLDIR holds the name of the directory property to edit
     * (for example "INSTALLFOLDER"), not the path itself. */
    WCHAR installProperty[64];
    DWORD cchInstallProperty = (DWORD)(sizeof(installProperty) / sizeof(installProperty[0]));
    if (MsiGetPropertyW(hInstall, L"WIXUI_INSTALLDIR", installProperty, &cchInstallProperty) != ERROR_SUCCESS ||
        installProperty[0] == L'\0')
    {
        lstrcpynW(installProperty, L"INSTALLFOLDER", (int)(sizeof(installProperty) / sizeof(installProperty[0])));
    }

    PickerThreadData* data = (PickerThreadData*)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(PickerThreadData));
    if (data == NULL)
    {
        return ERROR_SUCCESS;
    }

    {
        DWORD cch = (DWORD)(sizeof(data->current) / sizeof(data->current[0]));
        if (MsiGetPropertyW(hInstall, installProperty, data->current, &cch) != ERROR_SUCCESS)
        {
            data->current[0] = L'\0';
        }
    }

    HANDLE thread = CreateThread(NULL, 0, PickerThreadProc, data, 0, NULL);
    if (thread != NULL)
    {
        WaitForSingleObject(thread, INFINITE);
        CloseHandle(thread);
        if (data->selected_length > 0 && data->selected[0] != L'\0')
        {
            MsiSetPropertyW(hInstall, installProperty, data->selected);
        }
    }

    HeapFree(GetProcessHeap(), 0, data);
    return ERROR_SUCCESS;
}
