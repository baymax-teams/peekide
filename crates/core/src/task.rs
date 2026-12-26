//! 任务上下文：rpc 参数里带 `taskId` 时，整个调用链里的 git 进程自动支持取消与进度。
//!
//! 注意：上下文存在 tokio task_local 里。需要并发时用 `futures`/`tokio::join!`，
//! 若必须 `tokio::spawn`，请用 [`current`] 取出并用 [`scope`] 重新包裹。
use crate::error::{Result, RpcError};
use std::future::Future;
use std::path::Path;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct TaskCtx {
    pub id: Option<String>,
    pub cancel: CancellationToken,
}

tokio::task_local! {
    static CURRENT: TaskCtx;
}

pub fn current() -> TaskCtx {
    CURRENT
        .try_with(|t| t.clone())
        .unwrap_or_else(|_| TaskCtx { id: None, cancel: CancellationToken::new() })
}

pub async fn scope<F: Future>(ctx: TaskCtx, fut: F) -> F::Output {
    CURRENT.scope(ctx, fut).await
}

/// 命令写工作区时，取消后最多还等它多久。
const GRACE: Duration = Duration::from_secs(30);

/// 运行一条会改写工作区的 git 命令。中途杀掉检出或合并，会留下大量改了一半的文件，和用户自己的改动分不开。
/// git 写工作区期间一直持有索引锁：取消时锁还在就等它写完，超过 [`GRACE`]（LFS 下载卡住）才真正中止；
/// 锁不在说明没有在写（例如正在运行钩子），立即中止。尚未开始就已取消的不再执行。
pub async fn finish_writing<T, F: Future<Output = Result<T>>>(root: &Path, f: F) -> Result<T> {
    let lock = crate::base::git_dir(root)?.join("index.lock");
    write_guarded(GRACE, || lock.exists(), f).await
}

async fn write_guarded<T, F: Future<Output = Result<T>>>(grace: Duration, writing: impl Fn() -> bool, f: F) -> Result<T> {
    let outer = current();
    if outer.cancel.is_cancelled() {
        return Err(RpcError::canceled());
    }
    let inner = CancellationToken::new();
    let mut work = Box::pin(scope(TaskCtx { id: outer.id, cancel: inner.clone() }, f));
    let late = async {
        outer.cancel.cancelled().await;
        let end = Instant::now() + grace;
        // 连续几次都没看到才算数：命令可能刚启动，正要去拿锁。
        // 看着它写完的，多半马上就要正常结束，再多等一会儿；在跑钩子的才会等到头。
        let (mut free, mut enough) = (0, 4);
        while free < enough && Instant::now() < end {
            if writing() {
                (free, enough) = (0, 100);
            } else {
                free += 1;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::select! {
        biased;
        r = &mut work => return r,
        _ = late => inner.cancel(),
    }
    work.await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_canceled_write_finishes_unless_it_hangs() {
        let ctx = || TaskCtx { id: None, cancel: CancellationToken::new() };
        let ms = Duration::from_millis;
        // 取消之后很快就能做完：等它。
        let c = ctx();
        let write = write_guarded(ms(5000), || true, async {
            c.cancel.cancel();
            tokio::time::sleep(ms(200)).await;
            Ok(1)
        });
        assert_eq!(scope(c.clone(), write).await.unwrap(), 1);
        // 之后的步骤不再开始。
        assert!(scope(c, write_guarded(ms(5000), || true, async { Ok(1) })).await.unwrap_err().is_canceled());
        // 卡住的在宽限之后中止。
        for (grace, writing) in [(ms(50), true), (ms(60_000), false)] {
            let c = ctx();
            let hang = write_guarded(grace, || writing, async {
                c.cancel.cancel();
                current().cancel.cancelled().await;
                Err::<(), _>(RpcError::canceled())
            });
            // 没有在写的不必等宽限。
            let r = tokio::time::timeout(ms(5000), scope(c.clone(), hang)).await.unwrap();
            assert!(r.unwrap_err().is_canceled());
        }
    }
}
