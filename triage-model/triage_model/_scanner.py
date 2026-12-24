import os
import pathlib
import sys


def ensure_scanner_importable() -> None:
    try:
        import aps_scanner  # noqa: F401

        return
    except ImportError:
        pass
    override = os.environ.get("APS_SCANNER_DIR", "").strip()
    candidate = (
        pathlib.Path(override)
        if override
        else pathlib.Path(__file__).resolve().parents[2] / "scanner"
    )
    if (candidate / "aps_scanner" / "__init__.py").is_file():
        sys.path.append(str(candidate))
    import aps_scanner  # noqa: F401  (raises ImportError when still missing)


ensure_scanner_importable()
