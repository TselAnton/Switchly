"""Provision disposable, network-isolated Windows evaluation guests."""
from contextlib import contextmanager
import hashlib
import io
from pathlib import Path
import secrets
import shutil
import subprocess as sp
import sys
from xml.sax.saxutils import escape

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
LAB = ROOT / ".tools/pair"
QEMU = LAB / "qemu"
IMAGES = {
    10: ("db/download/444969d5-f34g-4e03-ac9d-1f9786c69161/"
         "19044.1288.211006-0501.21h2_release_svc_refresh_CLIENT_LTSC_EVAL_x64FRE_en-us.iso",
         "e4ab2e3535be5748252a8d5d57539a6e59be8d6726345ee10e7afd2cb89fefb5"),
    11: ("dbazure/888969d5-f34g-4e03-ac9d-1f9786c66749/"
         "26100.1742.240906-0331.ge_release_svc_refresh_CLIENT_LTSC_EVAL_x64FRE_en-us.iso",
         "67cec5865eaa037a72ddc633a717a10a2bed50778862267223ddb9c60ef5da68")
}
QEMU_HASH = ("ce9e978ccf715a9cb987c7097ce7e99eb60567af771672eb215895943e89e3e0"
             "fa86dafa21394cd4dcfcb9b3f796515c43daa3dd1bef8983917bcc0466a6d2c8")


def digest(path, algo="sha256"):
    with path.open("rb") as f:
        return hashlib.file_digest(f, algo).hexdigest()


def check_image(path, n):
    if digest(path) != IMAGES[n][1]:
        raise ValueError(f"Invalid Windows {n} SHA256")


def budget(used, addition):
    if used + addition > 100_000_000_000:
        raise ValueError("Pair lab would exceed 100 GB")


def capacity(used, free):
    # Leave headroom to stop two writers even if both snapshots grow.
    budget(used, 6_000_000_000)
    if free < 8_000_000_000:
        raise OSError("Insufficient storage for guest snapshots")


def check_space():
    used = sum(p.stat().st_size for p in LAB.rglob("*") if p.is_file())
    capacity(used, shutil.disk_usage(LAB).free)


def prepare():
    LAB.mkdir(parents=True, exist_ok=True)
    seven = shutil.which("7z") or r"C:\Program Files\7-Zip\7z.exe"
    def download(url, dest):
        if not dest.exists():
            tmp = dest.with_suffix(".part")
            sp.run(["curl.exe", "-fSL", "--retry", "3", "--max-time", "2400",
                    "--proto", "=https", url, "-o", tmp], check=True)
            tmp.rename(dest)
    archive = LAB / "qemu.exe"
    download("https://qemu.weilnetz.de/w64/qemu-w64-setup-20261218.exe", archive)
    if digest(archive, "sha512") != QEMU_HASH:
        raise ValueError("Invalid QEMU archive")
    sp.run([seven, "x", archive, f"-o{QEMU}", "*.dll", "share/*",
            "qemu-system-x86_64.exe", "qemu-img.exe", "-y"], check=True)
    sp.run([sys.executable, "-m", "pip", "install", "--target", LAB / "lib",
            "pycdlib==1.14.0"], check=True)
    for n, (path, _) in IMAGES.items():
        iso = LAB / f"win{n}.iso"
        download("https://software-static.download.prss.microsoft.com/" + path, iso)
        check_image(iso, n)


def network(n, ports):
    i = (10, 11).index(n)
    return f"socket,id=lan,udp=127.0.0.1:{ports[1-i]},localaddr=127.0.0.1:{ports[i]}"


def vm_args(n, ports, serial, install):
    # All drives are fixed relative names inside LAB. No user networking or shared folders.
    drive = "install" if install else "base"
    args = [str(QEMU / "qemu-system-x86_64.exe"), "-name", f"SWPAIR{n}",
            "-machine", "q35", "-accel", "whpx", "-cpu", "host", "-smp", "2",
            "-smbios", "type=1,manufacturer=SWPAIR-LAB",
            "-m", "3072", "-display", "none", "-qmp", "stdio", "-monitor", "none",
            "-serial", f"tcp:127.0.0.1:{serial}", "-no-user-config",
            "-netdev", network(n, ports), "-device", f"e1000,netdev=lan,id=nic,mac=52:54:00:51:00:{n}",
            "-drive", f"file={drive}{n}.qcow2,format=qcow2,if=ide,index=0",
            "-drive", f"file=seed{n}.iso,media=cdrom,if=ide,index=3,readonly=on",
            "-rtc", "base=localtime"]
    if install:
        args += ["-drive", f"file=win{n}.iso,media=cdrom,if=ide,index=2,readonly=on",
                 "-boot", "order=cd"]
    else:
        args += ["-snapshot", "-boot", "order=c"]
    return args


def answer(n, password):
    if n not in IMAGES:
        raise ValueError("Unknown guest")
    pw = escape(password)
    def component(name, body):
        return (f'<component name="Microsoft-Windows-{name}" processorArchitecture="amd64" '
                'publicKeyToken="31bf3856ad364e35" language="neutral" versionScope="nonSxS">'
                f'{body}</component>')
    lang = """<InputLocale>0409:00000409</InputLocale><SystemLocale>en-US</SystemLocale>
            <UILanguage>en-US</UILanguage><UserLocale>en-US</UserLocale>"""
    account = f"""<Value>{pw}</Value><PlainText>true</PlainText>"""
    shell = f"""<OOBE><HideEULAPage>true</HideEULAPage><HideWirelessSetupInOOBE>true</HideWirelessSetupInOOBE>
      <HideOnlineAccountScreens>true</HideOnlineAccountScreens><ProtectYourPC>3</ProtectYourPC></OOBE>
      <UserAccounts><LocalAccounts><LocalAccount wcm:action="add"><Name>SwitchlyLab</Name>
      <Group>Administrators</Group><Password>{account}</Password></LocalAccount></LocalAccounts></UserAccounts>
      <AutoLogon><Username>SwitchlyLab</Username><Enabled>true</Enabled><LogonCount>100</LogonCount>
      <Password>{account}</Password></AutoLogon>
      <FirstLogonCommands><SynchronousCommand wcm:action="add"><Order>1</Order>
      <CommandLine>cmd /c C:\\pair.cmd</CommandLine></SynchronousCommand></FirstLogonCommands>"""
    setup = r"""<UserData><AcceptEula>true</AcceptEula></UserData>
      <RunSynchronous><RunSynchronousCommand wcm:action="add"><Order>1</Order>
      <Path>cmd /c for %i in (D E F G H I J) do if exist %i:\swdeploy.cmd call %i:\swdeploy.cmd</Path>
      </RunSynchronousCommand></RunSynchronous>"""
    return f"""<unattend xmlns="urn:schemas-microsoft-com:unattend" xmlns:wcm="http://schemas.microsoft.com/WMIConfig/2002/State">
      <settings pass="windowsPE">{component('International-Core-WinPE',lang)}{component('Setup',setup)}</settings>
      <settings pass="specialize">{component('Shell-Setup',f'<ComputerName>SWPAIR{n}</ComputerName>')}</settings>
      <settings pass="oobeSystem">{component('International-Core',lang)}{component('Shell-Setup',shell)}</settings>
      </unattend>"""


def graphics_runtime():
    # Pinned inputs for a separate diagnostic run, never bundled into Switchly.
    files = {
        "MESA.DLL":("mesa/x64/opengl32.dll","16ba5ccd3626ef99f985cd664cc69ad491ba5fed0d4c3824e2d80e93be31ee8c"),
        "GALLIUM.DLL":("mesa/x64/libgallium_wgl.dll","c243a1ccdf4c3d26c1ef6ed35a2f0053e91299d42276497e84bbd6c67f234060"),
        "WEBVIEW.EXE":("webview.exe","3676000d661ef2532b384d985c4e508862f3f7c0426a9e7c66895c28d9f0c8ac"),
    }
    def fetch(name,url,expected):
        path=LAB / name
        if not path.exists():
            sp.run(["curl.exe","-fsSL","--max-time","600","--retry","2",
                    "--proto","=https",url,"-o",path],check=True)
        if digest(path)!=expected:
            raise ValueError(f"Unexpected graphics dependency {name}")
        return path
    if not (LAB / files["MESA.DLL"][0]).exists():
        archive=fetch("mesa.7z","https://github.com/pal1000/mesa-dist-win/releases/download/"
                      "26.3.3/mesa3d-26.3.3-release-mingw.7z",
                      "fd4038ac84d1e95b72675178c9fe02b92ae5eb8b8683d3bfe64c21704944e97e")
        sp.run([shutil.which("7z") or r"C:\Program Files\7-Zip\7z.exe","x",archive,
                f"-o{LAB / 'mesa'}","x64/opengl32.dll","x64/libgallium_wgl.dll","-y"],check=True)
    fetch("webview.exe","https://msedge.sf.dl.delivery.mp.microsoft.com/filestreamingservice/"
          "files/dce095bb-66f3-4fd6-b0f0-fe4592ee7bc4/MicrosoftEdgeWebView2RuntimeInstallerX64.exe",
          files["WEBVIEW.EXE"][1])
    for name,(path,expected) in files.items():
        if digest(LAB / path)!=expected:
            raise ValueError(f"Invalid graphics dependency {name}")
    return {key:LAB/path for key,(path,_) in files.items()}


def media(n, install, setup=False, graphics=None, package_dir=None):
    sys.path.insert(0, str(LAB / "lib"))
    import pycdlib
    iso = pycdlib.PyCdlib()
    iso.new(interchange_level=3, joliet=3, vol_ident="SWPAIR")
    def add(name, body):
        data = body.replace("\r\n", "\n").replace("\n", "\r\n").encode("ascii")
        iso.add_fp(io.BytesIO(data), len(data), iso_path="/"+name.upper()+";1", joliet_path="/"+name)
    if install:
        xml = answer(n, secrets.token_hex(16) + "Sw!")
        add("autounattend.xml", xml)
        add("swdeploy.cmd", (HERE / "deploy.cmd").read_text())
        add("pair.cmd", (HERE / "boot.cmd").read_text())
    else:
        iso.add_file(str(ROOT / "target/release/examples/pair_lab.exe"),
                     iso_path="/PROBE.EXE;1", joliet_path="/probe.exe")
        if setup:
            iso.add_file(str((package_dir or ROOT / "dist") / "Switchly-win-Setup.exe"),
                         iso_path="/SWSETUP.EXE;1", joliet_path="/SWSETUP.EXE")
        for name,path in (graphics or {}).items():
            iso.add_file(str(path),iso_path=f"/{name};1",joliet_path=f"/{name}")
    iso.write(str(LAB / f"seed{n}.iso"))
    iso.close()


@contextmanager
def staging(n):
    base = LAB / f"base{n}.qcow2"
    if base.exists():
        raise FileExistsError(f"Refusing to overwrite {base}")
    path = LAB / f"install{n}.qcow2"
    path.touch(exist_ok=False)
    try:
        yield path
        path.rename(base)
    finally:
        path.unlink(missing_ok=True)


def disk(n, path):
    check_image(LAB / f"win{n}.iso", n)
    budget(sum(p.stat().st_size for p in LAB.rglob("*") if p.is_file()), 32*1024**3)
    if shutil.disk_usage(LAB).free < 36*1024**3:
        raise OSError("Insufficient space")
    media(n, True)
    sp.run([QEMU / "qemu-img.exe", "create", "-f", "qcow2", path, "32G"], check=True)
