"""Put the native library, its header and the licence into a platform wheel."""

import os
import sysconfig
from pathlib import Path

from hatchling.builders.hooks.plugin.interface import BuildHookInterface


class CustomBuildHook(BuildHookInterface):
    def initialize(self, version, build_data):
        # An editable install reads the header from the repository and the library copied into src/vocal_mage/.
        if version == "editable":
            return
        library = os.environ.get("VOCAL_MAGE_LIB")
        if not library:
            raise RuntimeError("set VOCAL_MAGE_LIB to the built vocal_mage shared library")
        repo = Path(self.root).parents[1]
        notices = repo / "NOTICES.txt"
        if not notices.is_file():
            raise RuntimeError("write NOTICES.txt first: python scripts/notices.py > NOTICES.txt")
        platform = sysconfig.get_platform().replace("-", "_").replace(".", "_")
        build_data["pure_python"] = False
        build_data["tag"] = f"py3-none-{platform}"
        build_data["force_include"].update(
            {
                str(Path(library).resolve()): f"vocal_mage/{Path(library).name}",
                str(repo / "crates/vocal-mage-ffi/include/vocal_mage.h"): "vocal_mage/vocal_mage.h",
                str(repo / "LICENSE"): "vocal_mage/LICENSE",
                str(notices): "vocal_mage/NOTICES.txt",
            }
        )
