"""Build the embedded Moonlight viewer for the HarmonyOS Rust target."""
import os
from pathlib import Path
import runpy
import subprocess
import sys

root = Path(__file__).resolve().parent
host = runpy.run_path(str(root / "build-host.py"))
out = Path(sys.argv[1]).resolve()
triple = sys.argv[2]
ndk = Path(os.environ["OHOS_NDK"])
llvm = ndk / "llvm/bin"
abi, openssl_target = {
    "aarch64-unknown-linux-ohos": ("arm64-v8a", "linux-aarch64"),
    "x86_64-unknown-linux-ohos": ("x86_64", "linux-x86_64"),
}[triple]
prefix = out / "prefix"
if not (prefix / "lib/libcrypto.a").is_file():
    downloads = Path(os.environ.get("MUSTER_DOWNLOAD_CACHE", out))
    downloads.mkdir(parents=True, exist_ok=True)
    archive = host["download"](downloads, "openssl-3.6.5.tar.gz",
        "https://codeload.github.com/openssl/openssl/tar.gz/refs/tags/openssl-3.6.5",
        "f3091b7ccb41a11d877b7406b7afc9dd9c5003d299c6bb33cff882127bc06c91")
    src = host["extract"](archive, out, "openssl-openssl-3.6.5")
    build = out / "openssl-build"
    build.mkdir(exist_ok=True)
    env = dict(os.environ, CC=str(llvm / (triple + "-clang")), AR=str(llvm / "llvm-ar"),
               RANLIB=str(llvm / "llvm-ranlib"))
    host["run"](src / "Configure", openssl_target, "no-shared", "no-tests", "no-module",
                "--prefix=" + str(prefix), "--libdir=lib", cwd=build, env=env)
    host["run"]("make", "-j8", "build_libs", cwd=build, env=env)
    host["run"]("make", "install_dev", cwd=build, env=env)

cmake = ndk / "build-tools/cmake/bin/cmake"
obj = out / "moonlight"
host["run"](cmake, "-S", root, "-B", obj, "-G", "Ninja",
            "-DCMAKE_MAKE_PROGRAM=" + str(cmake.parent / "ninja"),
            "-DCMAKE_TOOLCHAIN_FILE=" + str(ndk / "build/cmake/ohos.toolchain.cmake"),
            "-DOHOS_ARCH=" + abi, "-DCMAKE_BUILD_TYPE=Release", "-DBUILD_SHARED_LIBS=OFF",
            "-DOPENSSL_INCLUDE_DIR=" + str(prefix / "include"),
            "-DOPENSSL_CRYPTO_LIBRARY=" + str(prefix / "lib/libcrypto.a"),
            "-DOPENSSL_SSL_LIBRARY=" + str(prefix / "lib/libssl.a"))
host["run"](cmake, "--build", obj, "--target", "muster-moonlight", "--parallel", "8")
# Pass each path as an MRI quoted string so a checkout can contain spaces.
libs = [obj / "libmuster-moonlight.a", obj / "moonlight-common-c/libmoonlight-common-c.a",
        obj / "moonlight-common-c/enet/libenet.a", prefix / "lib/libcrypto.a"]
commands = ['create "libmuster_mobile_video.a"'] + ['addlib "' + str(p) + '"' for p in libs]
subprocess.run([llvm / "llvm-ar", "-M"], cwd=out, check=True,
               input="\n".join(commands + ["save", "end", ""]), text=True)
