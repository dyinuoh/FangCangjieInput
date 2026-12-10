#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""從教育部《成語典》文字資料庫（xlsx）取出詞目，產生 data/idioms.tsv。

用法：
    python tools/idioms/import_idioms.py dict_idioms_2020_20260929.xlsx -o data/idioms.tsv

只取「編號」「成語」「主條成語／非主條成語」三欄；詞目一字不改（授權為 CC BY-ND 3.0 TW，
使用說明見 data/licenses/moe-idioms-usage.pdf）。只用 Python 標準函式庫。
輸出：成語<Tab>編號<Tab>主條（1＝主條、0＝非主條），依編號排序。
"""
import argparse
import re
import sys
import zipfile
import xml.etree.ElementTree as ET

NS = {"m": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}
REL = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id"


def col_index(ref):
    letters = re.match(r"[A-Z]+", ref).group(0)
    n = 0
    for ch in letters:
        n = n * 26 + (ord(ch) - 64)
    return n - 1


def cell_text(c, shared):
    t = c.get("t")
    if t == "s":
        v = c.find("m:v", NS)
        return shared[int(v.text)] if v is not None else ""
    if t == "inlineStr":
        return "".join(x.text or "" for x in c.iter("{%s}t" % NS["m"]))
    v = c.find("m:v", NS)
    return v.text if v is not None and v.text else ""


def read_rows(path):
    with zipfile.ZipFile(path) as z:
        shared = []
        if "xl/sharedStrings.xml" in z.namelist():
            root = ET.fromstring(z.read("xl/sharedStrings.xml"))
            for si in root.findall("m:si", NS):
                shared.append("".join(x.text or "" for x in si.iter("{%s}t" % NS["m"])))
        wb = ET.fromstring(z.read("xl/workbook.xml"))
        first = wb.find("m:sheets/m:sheet", NS)
        rels = ET.fromstring(z.read("xl/_rels/workbook.xml.rels"))
        target = None
        for r in rels:
            if r.get("Id") == first.get(REL):
                target = r.get("Target")
        target = target.lstrip("/")
        if not target.startswith("xl/"):
            target = "xl/" + target
        sheet = ET.fromstring(z.read(target))
        for row in sheet.iter("{%s}row" % NS["m"]):
            cells = {}
            for c in row.findall("m:c", NS):
                cells[col_index(c.get("r"))] = cell_text(c, shared)
            if cells:
                width = max(cells) + 1
                yield [cells.get(i, "") for i in range(width)]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("xlsx")
    ap.add_argument("-o", required=True)
    a = ap.parse_args()
    rows = read_rows(a.xlsx)
    header = next(rows)
    try:
        c_id, c_text, c_kind = header.index("編號"), header.index("成語"), header.index("主條成語／非主條成語")
    except ValueError:
        sys.exit("找不到「編號」「成語」「主條成語／非主條成語」欄位：" + "、".join(header))
    out = []
    seen = set()
    for r in rows:
        get = lambda i: r[i].strip() if i < len(r) else ""
        text, num, kind = get(c_text), get(c_id), get(c_kind)
        if not text:
            continue
        if "\t" in text or "\n" in text:
            sys.exit(f"詞目含有 Tab 或換行：{text!r}")
        if text in seen:
            continue
        seen.add(text)
        out.append((int(float(num)), text, 1 if kind.startswith("主條") else 0))
    out.sort()
    with open(a.o, "w", encoding="utf-8", newline="\n") as f:
        f.write("# 方倉輸入法成語表：成語<Tab>編號<Tab>主條（1＝主條、0＝非主條）\n")
        f.write("# 由 tools/idioms/import_idioms.py 從教育部《成語典》（版本 2020_20260929）產生，來源與授權見 data/LICENSES.md\n")
        for num, text, main in out:
            f.write(f"{text}\t{num}\t{main}\n")
    print(f"共 {len(out)} 條（主條 {sum(m for _, _, m in out)}）", file=sys.stderr)


if __name__ == "__main__":
    main()
