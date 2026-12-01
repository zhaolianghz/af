import { Component, type ErrorInfo, type ReactNode } from "react";
import { AlertTriangle, RotateCcw } from "lucide-react";

interface ErrorBoundaryProps {
  label?: string;
  onReset?: () => void;
  children: ReactNode;
}

interface ErrorBoundaryState {
  error: Error | null;
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error(`[ErrorBoundary:${this.props.label ?? "app"}]`, error, info.componentStack);
  }

  private handleReset = () => {
    this.setState({ error: null });
    this.props.onReset?.();
  };

  render() {
    const { error } = this.state;
    if (!error) {
      return this.props.children;
    }

    return (
      <div className="flex h-full min-h-[260px] w-full items-center justify-center bg-[#0b0e14] p-6 text-slate-200">
        <div className="w-full max-w-md rounded-xl border border-red-500/40 bg-[#111620] p-5 shadow-2xl">
          <div className="flex items-center gap-2 text-red-400">
            <AlertTriangle className="h-5 w-5 shrink-0" />
            <h2 className="text-sm font-semibold">
              {this.props.label ? `${this.props.label} 渲染异常` : "界面渲染出现异常"}
            </h2>
          </div>
          <p className="mt-2 text-xs leading-relaxed text-slate-400">
            本地 SQLite 数据、账本和策略均未受损，可尝试重载当前视图继续使用。
          </p>
          <pre className="mt-3 max-h-32 overflow-auto rounded border border-slate-800 bg-[#0b0e14] p-2.5 font-mono text-[11px] text-red-300">
            {error.message || "未知前端异常"}
          </pre>
          <div className="mt-4 flex flex-wrap gap-2">
            <button
              type="button"
              onClick={this.handleReset}
              className="flex items-center gap-1.5 rounded bg-amber-500 px-3 py-1.5 text-xs font-semibold text-slate-950 hover:bg-amber-400"
            >
              <RotateCcw className="h-3.5 w-3.5" />
              重载当前页
            </button>
            <button
              type="button"
              onClick={() => window.location.reload()}
              className="rounded border border-slate-700 px-3 py-1.5 text-xs text-slate-300 hover:bg-slate-800"
            >
              刷新整个工作台
            </button>
          </div>
        </div>
      </div>
    );
  }
}
