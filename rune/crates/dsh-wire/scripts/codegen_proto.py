#!/usr/bin/env python3
"""codegen_proto: Typert contract.json -> Rust serde types feasibility prototype.

Generates Rust types + typed client functions for 3 representative endpoints
(session/create, session/prompt, session/page) into src/gen_proto.rs.

NOT production codegen — a Phase-2 feasibility probe. See codegen-notes.md for
the analysis of what is/ isn't mechanical.

Usage: python crates/dsh-wire/scripts/codegen_proto.py  (from rune/ workspace root)
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]  # DSH-Desktop/
CONTRACT = ROOT / "scripts/spike/out/contract.json"
OUT = Path(__file__).resolve().parents[1] / "src/gen_proto.rs"

ENDPOINTS = ["session/create", "session/prompt", "session/page"]

# JSON Schema `number` erases integer-ness. Fields known-integral by wire-facts
# empiricism get explicit integer types; everything else falls back to f64.
# This override table is the honest cost of codegen — see codegen-notes.md.
INT_FIELDS = {"seq", "throughSeq", "beforeSeq", "maxMessages", "minMessages", "minTurns", "atSeq", "updatedAt"}

# zod lazy/json opaque signature: anyOf of exactly [null, string, number, false, true, array-ref, object-ref]
def is_opaque_json(schema):
    if not isinstance(schema, dict):
        return False
    if "$ref" in schema:
        return True
    branches = schema.get("anyOf")
    if not branches or len(branches) < 5:
        return False
    kinds = set()
    for b in branches:
        if not isinstance(b, dict):
            return False
        if b.get("type") == "null" or b.get("const") is None and "const" in b:
            kinds.add("null")
        elif b.get("type") == "string":
            kinds.add("string")
        elif b.get("type") == "number":
            kinds.add("number")
        elif b.get("type") == "boolean":
            kinds.add("boolean")
        elif b.get("type") == "array":
            kinds.add("array")
        elif b.get("type") == "object" and "additionalProperties" in b:
            kinds.add("object")
    return {"null", "string", "number", "boolean", "array", "object"} <= kinds


def rust_type_name(name):
    """camelCase / kebab / whatever -> PascalCase."""
    parts = re.split(r"[^A-Za-z0-9]+", name)
    return "".join(p[:1].upper() + p[1:] for p in parts if p)


def rust_field_name(name):
    """camelCase wire name -> snake_case."""
    s = re.sub(r"([A-Z])", r"_\1", name).lower().strip("_")
    if s in ("type", "kind", "match", "ref", "box", "move", "self", "super", "crate", "mod", "fn", "struct", "enum", "where", "use", "pub", "let", "const", "static", "loop", "in", "impl", "trait", "async", "await", "dyn"):
        s = s + "_"
    return s


def collapse_allof(schema):
    """zod branded types: allOf [real, {}, ...] -> the non-empty branch."""
    while isinstance(schema, dict) and "allOf" in schema:
        branches = [b for b in schema["allOf"] if isinstance(b, dict) and len(b) > 0]
        if len(branches) == 1:
            schema = branches[0]
        else:
            break
    return schema


class Gen:
    def __init__(self):
        self.decls = []
        self.emitted = set()
        self.notes = []

    def type_for(self, schema, hint, field_name=None):
        """Return Rust type string for a JSON schema, emitting helper types as needed."""
        schema = collapse_allof(schema)
        if not isinstance(schema, dict):
            return "serde_json::Value"
        if is_opaque_json(schema):
            return "serde_json::Value"

        # anyOf handling
        if "anyOf" in schema:
            branches = [collapse_allof(b) for b in schema["anyOf"]]
            non_null = [b for b in branches if not (b.get("type") == "null" or b.get("const") is None and "const" in b and b.get("type") != "boolean")]
            # nullable: single non-null branch + null branch
            if len(non_null) == 1 and len(branches) == 2:
                inner = self.type_for(non_null[0], hint, field_name)
                return f"Option<{inner}>" if not inner.startswith("Option<") else inner
            # string literal union -> enum
            if all(b.get("type") == "string" and "const" in b for b in branches):
                return self.emit_string_enum(hint, [b["const"] for b in branches])
            # object tagged union
            if all(b.get("type") == "object" for b in branches):
                return self.emit_tagged_enum(hint, branches)
            return "serde_json::Value"

        t = schema.get("type")
        if t == "string":
            if "const" in schema:
                # standalone const string: represent as String (validation loss documented)
                return "String"
            return "String"
        if t == "number":
            if field_name in INT_FIELDS:
                return "i64"
            return "f64"
        if t == "boolean":
            return "bool"
        if t == "array":
            inner = self.type_for(schema.get("items") or {}, hint + "Item")
            return f"Vec<{inner}>"
        if t == "object":
            if "properties" in schema:
                return self.emit_struct(hint, schema)
            if "additionalProperties" in schema:
                inner = self.type_for(schema["additionalProperties"], hint + "Val")
                return f"std::collections::HashMap<String, {inner}>"
            return "serde_json::Value"
        return "serde_json::Value"

    def emit_string_enum(self, name, consts):
        name = rust_type_name(name)
        if name in self.emitted:
            return name
        self.emitted.add(name)
        variants = []
        for c in consts:
            v = rust_type_name(c) or "Empty"
            if v[0].isdigit():
                v = "V" + v
            variants.append((v, c))
        body = "\n".join(f'    #[serde(rename = "{c}")]\n    {v},' for v, c in variants)
        self.decls.append(
            f"#[derive(Debug, Clone, Serialize, Deserialize)]\npub enum {name} {{\n{body}\n}}\n"
        )
        return name

    def emit_tagged_enum(self, name, branches):
        name = rust_type_name(name)
        if name in self.emitted:
            return name
        # find discriminator: shared property with distinct const per branch
        keys = [set((b.get("properties") or {}).keys()) for b in branches]
        shared = set.intersection(*keys) if keys else set()
        tag = None
        for k in sorted(shared):
            vals = []
            ok = True
            for b in branches:
                prop = collapse_allof((b.get("properties") or {}).get(k) or {})
                if "const" in prop:
                    vals.append(prop["const"])
                else:
                    ok = False
                    break
            if ok and len(set(vals)) == len(vals):
                tag = k
                break
        if tag is None:
            self.notes.append(f"{name}: object union without clean discriminator -> Value fallback")
            return "serde_json::Value"
        self.emitted.add(name)
        variants = []
        for b in branches:
            props = b.get("properties") or {}
            const_val = collapse_allof(props.get(tag) or {}).get("const", "variant")
            vname = rust_type_name(str(const_val))
            if not vname or vname[0].isdigit():
                vname = "V" + vname
            required = set(b.get("required") or [])
            fields = []
            for fname, fschema in props.items():
                if fname == tag:
                    continue
                fty = self.type_for(fschema, name + rust_type_name(fname), fname)
                optional = fname not in required
                fields.append((fname, fty, optional))
            variants.append((vname, const_val, fields))
        parts = []
        for vname, const_val, fields in variants:
            lines = [f'    #[serde(rename = "{const_val}")]']
            if not fields:
                lines.append(f"    {vname},")
            else:
                lines.append(f"    {vname} {{")
                for fname, fty, optional in fields:
                    rsname = rust_field_name(fname)
                    serde_attrs = [f'rename = "{fname}"']
                    if optional:
                        serde_attrs.append("default")
                        if not fty.startswith("Option<"):
                            fty = f"Option<{fty}>"
                        # Option fields skip serializing none
                        serde_attrs.append('skip_serializing_if = "Option::is_none"')
                    lines.append(f"        #[serde({', '.join(serde_attrs)})]")
                    # enum variant fields share the enum's visibility — no pub (E0449)
                    lines.append(f"        {rsname}: {fty},")
                lines.append("    },")
            parts.append("\n".join(lines))
        body = "\n".join(parts)
        self.decls.append(
            f'#[derive(Debug, Clone, Serialize, Deserialize)]\n#[serde(tag = "{tag}")]\npub enum {name} {{\n{body}\n}}\n'
        )
        return name

    def emit_struct(self, name, schema):
        name = rust_type_name(name)
        if name in self.emitted:
            return name
        self.emitted.add(name)
        props = schema.get("properties") or {}
        required = set(schema.get("required") or [])
        lines = []
        for fname, fschema in sorted(props.items()):
            fty = self.type_for(fschema, name + rust_type_name(fname), fname)
            optional = fname not in required
            rsname = rust_field_name(fname)
            attrs = [f'rename = "{fname}"']
            if optional:
                attrs.append("default")
                if not fty.startswith("Option<"):
                    fty = f"Option<{fty}>"
                attrs.append('skip_serializing_if = "Option::is_none"')
            lines.append(f"    #[serde({', '.join(attrs)})]")
            lines.append(f"    pub {rsname}: {fty},")
        body = "\n".join(lines)
        self.decls.append(
            f'#[derive(Debug, Clone, Serialize, Deserialize)]\npub struct {name} {{\n{body}\n}}\n'
        )
        return name


def find_endpoint(contract, name):
    for pkg, eps in contract["packages"].items():
        for ep in eps:
            if ep["endpoint"] == name:
                return ep
    raise KeyError(name)


def main():
    contract = json.loads(CONTRACT.read_text(encoding="utf-8"))
    gen = Gen()
    fns = []

    for ep_name in ENDPOINTS:
        ep = find_endpoint(contract, ep_name)
        base = rust_type_name(ep["namespace"] + "-" + ep["method"])
        json_params = [p for p in (ep.get("parameters") or []) if p.get("source") == "json"]

        # input type
        if json_params:
            in_schema = json_params[0].get("inputSchema") or {}
            wire_name = json_params[0].get("wire") or "request"
            in_type = gen.type_for(in_schema, base + "Request")
        else:
            in_type = None
            wire_name = None

        # result type
        res_schema = ep.get("resultSchema") or {}
        res_type = gen.type_for(res_schema, base + "Result") if res_schema else "serde_json::Value"

        # client fn
        if in_type:
            fns.append(
                f"""/// GENERATED PROTOTYPE: `{ep_name}` (wire param `{wire_name}`)
pub fn {ep['namespace']}_{ep['method']}(client: &crate::Client, request: &{in_type}) -> crate::Result<{res_type}> {{
    let payload = serde_json::json!({{"args": {{"{wire_name}": request}}}});
    let value = client.rpc("{ep_name}", payload)?;
    serde_json::from_value(value).map_err(|e| crate::WireError::Json(format!("{ep_name} decode: {{e}}")))
}}
"""
            )
        else:
            fns.append(
                f"""/// GENERATED PROTOTYPE: `{ep_name}` (zero-param)
pub fn {ep['namespace']}_{ep['method']}(client: &crate::Client) -> crate::Result<{res_type}> {{
    let value = client.rpc("{ep_name}", serde_json::json!({{"args":{{}}}}))?;
    serde_json::from_value(value).map_err(|e| crate::WireError::Json(format!("{ep_name} decode: {{e}}")))
}}
"""
            )

    header = """//! GENERATED BY scripts/codegen_proto.py — feasibility prototype, do not edit by hand.
//! Endpoints: session/create, session/prompt, session/page.
//! Regenerate: python crates/dsh-wire/scripts/codegen_proto.py
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

"""
    out = header + "\n".join(gen.decls) + "\n" + "\n".join(fns)
    OUT.write_text(out, encoding="utf-8")
    print(f"generated {OUT} ({len(out)} bytes, {len(gen.decls)} type decls, {len(fns)} fns)")
    for n in gen.notes:
        print("note:", n)


if __name__ == "__main__":
    sys.exit(main())
