// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";

import { guessDelimiter, parseCsv } from "./csv";

describe("parseCsv", () => {
  it("reads rows and fields", () => {
    expect(parseCsv("a,b,c\n1,2,3\n", 10).rows).toEqual([
      ["a", "b", "c"],
      ["1", "2", "3"],
    ]);
  });

  it("handles quotes, doubled quotes, delimiters and newlines inside quotes, and CRLF", () => {
    const table = parseCsv('name,note\r\n"Smith, J","said ""hi"""\r\n"two\nlines",x', 10);
    expect(table.rows).toEqual([
      ["name", "note"],
      ["Smith, J", 'said "hi"'],
      ["two\nlines", "x"],
    ]);
  });

  it("keeps empty fields and skips blank lines", () => {
    expect(parseCsv("a,,c\n\n,,\n", 10).rows).toEqual([
      ["a", "", "c"],
      ["", "", ""],
    ]);
  });

  it("stops at the row limit and says there is more", () => {
    const text = Array.from({ length: 100 }, (_, i) => `r${i},x`).join("\n");
    const table = parseCsv(text, 5);
    expect(table.rows).toHaveLength(5);
    expect(table.moreRows).toBe(true);
    expect(parseCsv("a,b\n1,2\n", 5).moreRows).toBe(false);
    expect(parseCsv("a,b\n1,2", 2).moreRows).toBe(false);
  });

  it("treats a stray quote inside a field as text", () => {
    expect(parseCsv('5" pipe,ok', 5).rows).toEqual([['5" pipe', "ok"]]);
  });
});

describe("guessDelimiter", () => {
  it("picks the delimiter with the most fields in the first line, ignoring quoted ones", () => {
    expect(guessDelimiter("a;b;c\n1;2;3")).toBe(";");
    expect(guessDelimiter("a\tb\tc")).toBe("\t");
    expect(guessDelimiter('"a,b,c";d')).toBe(";");
    expect(guessDelimiter("just text")).toBe(",");
  });

  it("is used when none is given", () => {
    expect(parseCsv("a;b\n1;2", 5).rows[1]).toEqual(["1", "2"]);
  });
});
