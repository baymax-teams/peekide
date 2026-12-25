//! 任务上下文：rpc 参数里带 `taskId` 时，整个调用链里的 git 进程自动支持取消与进度。
//!
//! 注意：上下文存在 tokio task_local 里。需要并发时用 `futures`/`tokio::join!`，
//! 若必须 `tokio::spawn`，请用 [`current`] 取出并用 [`scope`] 重新包裹。
use crate::error::{Result, RpcError};
use std::future::Future;
use std::time::Duration;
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

/// 命令写工作区时，取消后还等它多久。
pub const GRACE: Duration = Duration::from_secs(30);

/// 运行会改写工作区的操作。中途杀掉检出或合并，会留下大量改了一半的文件，和用户自己的改动分不开，
/// 因此取消后先等它做完；超过 `grace` 仍没结束（钩子或 LFS 下载卡住）才真正中止。
/// 尚未开始就已取消的不再执行。
pub async fn finish_writing<T, F: Future<Output = Result<T>>>(grace: Duration, f: F) -> Result<T> {
    let outer = current();
    if outer.cancel.is_cancelled() {
        return Err(RpcError::canceled());
    }
    let inner = CancellationToken::new();
    let mut work = Box::pin(scope(TaskCtx { id: outer.id, cancel: inner.clone() }, f));
    let late = async {
        outer.cancel.cancelled().await;
        tokio::time::sleep(grace).await;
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
        let write = finish_writing(ms(5000), async {
            c.cancel.cancel();
            tokio::time::sleep(ms(50)).await;
            Ok(1)
        });
        assert_eq!(scope(c.clone(), write).await.unwrap(), 1);
        // 之后的步骤不再开始。
        assert!(scope(c, finish_writing(ms(5000), async { Ok(1) })).await.unwrap_err().is_canceled());
        // 卡住的在宽限之后中止。
        let c = ctx();
        let hang = finish_writing(ms(50), async {
            c.cancel.cancel();
            current().cancel.cancelled().await;
            Err::<(), _>(RpcError::canceled())
        });
        assert!(scope(c.clone(), hang).await.unwrap_err().is_canceled());
    }
}
