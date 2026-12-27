// Runs during MSI uninstall only (see build-msi.sh): ask whether to delete
// this install's identity, contacts and chats, then drop protocol / autostart
// if they still point at this exe. Data lives under
// %LOCALAPPDATA%\com.ghalbol\data (prod) or ...\data\com.ghalbol.debug (dev).
// Prod never deletes a com.ghalbol.* debug subfolder.
// Placeholders __APP_ID__, __APP_LABEL__, __BIN_NAME__ are replaced by build-msi.sh.
// The whole body is guarded: any failure here must never block uninstall.
function PromptDeleteLocalData() {
    try {
        var shell = new ActiveXObject("WScript.Shell");
        var fso = new ActiveXObject("Scripting.FileSystemObject");
        try {
            var desk = shell.SpecialFolders("Desktop") + "\\__APP_LABEL__.lnk";
            if (fso.FileExists(desk)) {
                fso.DeleteFile(desk, true);
            }
            var pin =
                shell.ExpandEnvironmentStrings("%APPDATA%") +
                "\\Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar\\__APP_LABEL__.lnk";
            if (fso.FileExists(pin)) {
                fso.DeleteFile(pin, true);
            }
        } catch (ePin) {}

        var installDir = "";
        try {
            installDir = Session.Property("INSTALLFOLDER");
        } catch (e2) {
            installDir = "";
        }
        if (!installDir) {
            try {
                installDir =
                    shell.ExpandEnvironmentStrings("%LOCALAPPDATA%") +
                    "\\Programs\\__APP_LABEL__\\";
            } catch (eDir) {
                installDir = "";
            }
        }
        if (installDir && installDir.charAt(installDir.length - 1) !== "\\") {
            installDir += "\\";
        }
        var exe = installDir ? installDir + "__BIN_NAME__.exe" : "";

        try {
            shell.RegDelete("HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\\__APP_ID__");
        } catch (eRun) {}
        try {
            var cmd = "";
            try {
                cmd = shell.RegRead("HKCU\\Software\\Classes\\ghalbol\\shell\\open\\command\\");
            } catch (eRead) {}
            if (exe && cmd && cmd.indexOf(exe) >= 0) {
                deleteRegTree(shell, "HKCU\\Software\\Classes\\ghalbol");
            }
        } catch (eProto) {}
        // What the app writes for its notices (ghalbol_core/src/windows_notice.rs).
        try {
            var notices = "HKCU\\Software\\Classes\\AppUserModelId\\__APP_ID__\\";
            var notice = shell.RegRead(notices + "CustomActivator");
            shell.RegDelete(notices);
            if (/^\{[0-9A-Fa-f-]{36}\}$/.test(notice)) {
                shell.RegDelete("HKCU\\Software\\Classes\\CLSID\\" + notice + "\\LocalServer32\\");
                shell.RegDelete("HKCU\\Software\\Classes\\CLSID\\" + notice + "\\");
            }
        } catch (eNotice) {}

        var dataRoot =
            shell.ExpandEnvironmentStrings("%LOCALAPPDATA%") + "\\com.ghalbol\\data";
        var dataShown = dataRoot;
        var hasData = false;
        if ("__APP_ID__" === "com.ghalbol") {
            hasData = folderHasProdData(fso, dataRoot);
        } else {
            dataShown = dataRoot + "\\__APP_ID__";
            hasData = fso.FolderExists(dataShown);
        }
        if (!hasData) {
            return;
        }
        if (!promptWipe(shell, fso, dataShown)) {
            return;
        }
        if ("__APP_ID__" === "com.ghalbol") {
            deleteProdData(fso, dataRoot);
        } else {
            try {
                if (fso.FolderExists(dataShown)) {
                    fso.DeleteFolder(dataShown, true);
                }
            } catch (eDel) {}
        }
    } catch (e) {
        // Keep the data and let the uninstall continue.
    }
}

function folderHasProdData(fso, dataRoot) {
    if (!fso.FolderExists(dataRoot)) {
        return false;
    }
    try {
        var folder = fso.GetFolder(dataRoot);
        var files = new Enumerator(folder.Files);
        if (!files.atEnd()) {
            return true;
        }
        var subs = new Enumerator(folder.SubFolders);
        for (; !subs.atEnd(); subs.moveNext()) {
            var name = "" + subs.item().Name;
            if (name.indexOf("com.ghalbol.") !== 0) {
                return true;
            }
        }
    } catch (e) {}
    return false;
}

function deleteProdData(fso, dataRoot) {
    if (!fso.FolderExists(dataRoot)) {
        return;
    }
    try {
        var folder = fso.GetFolder(dataRoot);
        var files = new Enumerator(folder.Files);
        for (; !files.atEnd(); files.moveNext()) {
            try {
                fso.DeleteFile(files.item().Path, true);
            } catch (eF) {}
        }
        var subs = new Enumerator(folder.SubFolders);
        var doomed = [];
        for (; !subs.atEnd(); subs.moveNext()) {
            var name = "" + subs.item().Name;
            if (name.indexOf("com.ghalbol.") !== 0) {
                doomed.push(subs.item().Path);
            }
        }
        var i;
        for (i = 0; i < doomed.length; i++) {
            try {
                fso.DeleteFolder(doomed[i], true);
            } catch (eS) {}
        }
    } catch (e) {}
}

function deleteRegTree(shell, key) {
    try {
        shell.RegDelete(key + "\\shell\\open\\command\\");
    } catch (e1) {}
    try {
        shell.RegDelete(key + "\\shell\\open\\");
    } catch (e2) {}
    try {
        shell.RegDelete(key + "\\shell\\");
    } catch (e3) {}
    try {
        shell.RegDelete(key + "\\URL Protocol");
    } catch (e4) {}
    try {
        shell.RegDelete(key + "\\");
    } catch (e5) {}
}

function promptWipe(shell, fso, dir) {
    try {
        var tmp = shell.ExpandEnvironmentStrings("%TEMP%");
        var hta = tmp + "\\ghalbol_wipe___APP_ID__.hta";
        var out = tmp + "\\ghalbol_wipe___APP_ID__.txt";
        try {
            if (fso.FileExists(out)) {
                fso.DeleteFile(out, true);
            }
        } catch (e0) {}
        var outJs = out.replace(/\\/g, "\\\\");
        var dirHtml = String(dir)
            .replace(/&/g, "&amp;")
            .replace(/</g, "&lt;")
            .replace(/>/g, "&gt;");
        var html =
            "<html><head><meta http-equiv='X-UA-Compatible' content='IE=edge'/>" +
            "<title>Uninstall __APP_LABEL__ — local data</title>" +
            "<HTA:APPLICATION ID='GhalbolWipe' APPLICATIONNAME='__APP_LABEL__' " +
            "BORDER='dialog' SCROLL='no' SINGLEINSTANCE='yes' SYSMENU='yes'/>" +
            "<style>body{font:13px Segoe UI,sans-serif;margin:16px;}" +
            "label{display:block;margin:10px 0;}" +
            "button{margin-right:8px;min-width:110px;padding:4px 10px;}</style>" +
            "<script language='JScript'>function finish(ok){" +
            "var f=new ActiveXObject('Scripting.FileSystemObject');" +
            "var t=f.CreateTextFile('" +
            outJs +
            "',true);" +
            "if(ok && document.getElementById('d').checked){t.Write('1');}" +
            "else{t.Write('0');}t.Close();window.close();}</script></head><body>" +
            "<p><b>Local data for __APP_LABEL__ is on this computer.</b><br/>" +
            dirHtml +
            "<br/>It holds your identity, contacts and chats. Deleting it cannot be undone. Leave the box unchecked to keep everything.</p>" +
            "<label><input type='checkbox' id='d'/> Delete identity, contacts and chats</label>" +
            "<p style='margin-top:18px'>" +
            "<button onclick='finish(true)'>Continue</button>" +
            "<button onclick='finish(false)'>Keep all data</button></p>" +
            "</body></html>";
        var ts = fso.CreateTextFile(hta, true);
        ts.Write(html);
        ts.Close();
        var mshta =
            shell.ExpandEnvironmentStrings("%SystemRoot%") + "\\System32\\mshta.exe";
        if (!fso.FileExists(mshta)) {
            mshta = "mshta.exe";
        }
        shell.Run('"' + mshta + '" "' + hta + '"', 1, true);
        var wipe = false;
        if (fso.FileExists(out)) {
            var rf = fso.OpenTextFile(out, 1);
            var s = rf.AtEndOfStream ? "0" : rf.ReadAll();
            rf.Close();
            wipe = s.charAt(0) === "1";
        }
        try {
            if (fso.FileExists(hta)) {
                fso.DeleteFile(hta, true);
            }
            if (fso.FileExists(out)) {
                fso.DeleteFile(out, true);
            }
        } catch (e1) {}
        return wipe;
    } catch (e2) {
        return false;
    }
}
