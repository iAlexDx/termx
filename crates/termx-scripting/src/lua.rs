//! Lua 5.4 embebido y aislado: sin `io`, `os`, `package` ni `debug`.

use std::sync::Arc;

use mlua::{HookTriggers, Lua, LuaOptions, StdLib, Table, Value, Variadic, VmState};

use crate::ops::{Match, Ops};

const HOOK_EVERY: u32 = 1000;

pub async fn run(source: String, ops: Arc<Ops>, memory: usize) -> Result<(), String> {
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || run_blocking(&source, ops, memory, handle))
        .await
        .map_err(|e| format!("el script terminó de forma anormal: {e}"))?
}

fn run_blocking(
    source: &str,
    ops: Arc<Ops>,
    memory: usize,
    rt: tokio::runtime::Handle,
) -> Result<(), String> {
    let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8 | StdLib::COROUTINE;
    let lua = Lua::new_with(libs, LuaOptions::default()).map_err(lua_err)?;
    lua.set_memory_limit(memory).map_err(lua_err)?;
    {
        let ops = ops.clone();
        let triggers = HookTriggers {
            every_nth_instruction: Some(HOOK_EVERY),
            ..Default::default()
        };
        lua.set_hook(triggers, move |_, _| {
            if ops.is_cancelled() {
                Err(mlua::Error::runtime("cancelado"))
            } else {
                Ok(VmState::Continue)
            }
        })
        .map_err(lua_err)?;
    }
    install_api(&lua, ops, rt).map_err(lua_err)?;
    lua.load(source).set_name("=script").exec().map_err(lua_err)
}

fn lua_err(e: mlua::Error) -> String {
    match e {
        mlua::Error::CallbackError { cause, .. } => lua_err((*cause).clone()),
        mlua::Error::RuntimeError(m) => m,
        mlua::Error::SyntaxError { message, .. } => format!("error de sintaxis: {message}"),
        mlua::Error::MemoryError(m) => format!("sin memoria: {m}"),
        other => other.to_string(),
    }
}

fn install_api(lua: &Lua, ops: Arc<Ops>, rt: tokio::runtime::Handle) -> mlua::Result<()> {
    let termx = lua.create_table()?;
    let ext = |e: String| mlua::Error::runtime(e);

    let (o, h) = (ops.clone(), rt.clone());
    termx.set(
        "send",
        lua.create_function(move |_, text: String| h.block_on(o.send(&text)).map_err(ext))?,
    )?;

    let (o, h) = (ops.clone(), rt.clone());
    termx.set(
        "cmd",
        lua.create_function(move |_, (command, opts): (String, Option<Table>)| {
            let prompt: Option<String> = opts.as_ref().and_then(|t| t.get("prompt").ok());
            let timeout: Option<f64> = opts.as_ref().and_then(|t| t.get("timeout").ok());
            h.block_on(o.cmd(&command, prompt.as_deref(), timeout))
                .map_err(ext)
        })?,
    )?;

    let (o, h) = (ops.clone(), rt.clone());
    termx.set(
        "expect",
        lua.create_function(move |lua, (pattern, timeout): (String, Option<f64>)| {
            match h.block_on(o.expect(&pattern, timeout)).map_err(ext)? {
                Some(m) => Ok(Value::Table(match_table(lua, m)?)),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    let (o, h) = (ops.clone(), rt);
    termx.set(
        "wait",
        lua.create_function(move |_, secs: f64| h.block_on(o.wait(secs)).map_err(ext))?,
    )?;

    let o = ops.clone();
    let log = lua.create_function(move |_, args: Variadic<Value>| {
        o.log(join_values(&args));
        Ok(())
    })?;
    termx.set("log", log.clone())?;
    lua.globals().set("print", log)?;

    let o = ops;
    termx.set(
        "session",
        lua.create_function(move |lua, ()| {
            let info = o.info();
            let t = lua.create_table()?;
            t.set("name", info.name)?;
            t.set("protocol", info.protocol)?;
            t.set("vendor", info.vendor)?;
            t.set("mode", info.mode)?;
            t.set("hostname", info.hostname)?;
            Ok(t)
        })?,
    )?;

    lua.globals().set("termx", termx)?;
    Ok(())
}

fn match_table(lua: &Lua, m: Match) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("match", m.matched)?;
    t.set("before", m.before)?;
    let groups = lua.create_table()?;
    for (i, g) in m.groups.into_iter().enumerate() {
        groups.set(i + 1, g)?;
    }
    t.set("groups", groups)?;
    Ok(t)
}

fn join_values(args: &[Value]) -> String {
    args.iter()
        .map(|v| match v {
            Value::String(s) => s.to_string_lossy(),
            Value::Nil => "nil".into(),
            Value::Boolean(b) => b.to_string(),
            Value::Integer(i) => i.to_string(),
            Value::Number(n) => n.to_string(),
            other => format!("<{}>", other.type_name()),
        })
        .collect::<Vec<_>>()
        .join("\t")
}
