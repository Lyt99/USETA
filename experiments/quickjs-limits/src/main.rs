use rquickjs::{function::Func, Context, Runtime};
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // This is an engine-level experiment only: the process itself remains unrestricted.
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(4 * 1024 * 1024);
    runtime.set_max_stack_size(256 * 1024);
    let context = Context::full(&runtime)?;

    context.with(|ctx| -> rquickjs::Result<()> {
        let answer: i32 = ctx.eval("20 + 22")?;
        assert_eq!(answer, 42);
        ctx.globals().set("hostApi", Func::from(|| 7_i32))?;
        let value: i32 = ctx.eval("hostApi()")?;
        assert_eq!(value, 7);
        let globals: String = ctx.eval(
            "['process','require','fetch','os','std'].map(x => typeof globalThis[x]).join(',')",
        )?;
        assert_eq!(globals, "undefined,undefined,undefined,undefined,undefined");
        let escape: String = ctx.eval(
            "try { hostApi.constructor('return process')(); 'unexpected' } catch (e) { e.name }",
        )?;
        assert_eq!(escape, "ReferenceError");
        println!("PASS: ordinary JS and the explicitly supplied host function worked");
        println!("PASS: Node/process/network globals were absent in this QuickJS context");
        println!("PASS: the tested host-function constructor probe could not obtain process");
        let small: i32 = ctx.eval("new Uint8Array(1024).length")?;
        assert_eq!(small, 1024);
        let large: String = ctx.eval(
            "try { new ArrayBuffer(64 * 1024 * 1024); 'unexpected-success' } catch (e) { String(e) }",
        )?;
        assert_ne!(large, "unexpected-success", "memory limit did not reject allocation");
        println!("PASS: 64 MiB allocation rejected with 4 MiB runtime limit: {large}");
        Ok(())
    })?;

    let start = Instant::now();
    runtime.set_interrupt_handler(Some(Box::new(move || start.elapsed() >= Duration::from_millis(100))));
    let loop_result = context.with(|ctx| ctx.eval::<(), _>("while (true) {}"));
    assert!(loop_result.is_err(), "infinite loop was not interrupted");
    assert!(start.elapsed() < Duration::from_secs(5), "interruption exceeded deadline");
    println!("PASS: infinite JS loop interrupted after {} ms", start.elapsed().as_millis());
    println!("RESULT: engine-level restrictions only; OS isolation and broker access remain untested");
    Ok(())
}
