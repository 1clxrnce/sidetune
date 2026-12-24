// The app's icon, the one beside the clock, and the manifest that gives it Windows' current text boxes.
fn main() {
    println!("cargo:rerun-if-changed=assets");
    let mut r = winresource::WindowsResource::new();
    r.set_icon("assets/icon.ico").set_icon_with_id("assets/tray.ico", "2").set("ProductName", "SideTune").set("FileDescription", "SideTune");
    r.set_manifest(
        r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
</assembly>"#,
    );
    r.compile().expect("the Windows resource compiler");
}
