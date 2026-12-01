import { useEffect, useRef } from "react";
import { ColorType, LineSeries, createChart, type IChartApi, type ISeriesApi } from "lightweight-charts";

export interface NavPoint {
  date: string;
  nav: number;
}

interface NavCurveChartProps {
  primaryLabel: string;
  primarySeries: NavPoint[];
  secondaryLabel?: string;
  secondarySeries?: NavPoint[];
  height?: number;
}

export function NavCurveChart({
  primaryLabel,
  primarySeries,
  secondaryLabel,
  secondarySeries,
  height = 220,
}: NavCurveChartProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<IChartApi | null>(null);
  const s1Ref = useRef<ISeriesApi<"Line"> | null>(null);
  const s2Ref = useRef<ISeriesApi<"Line"> | null>(null);

  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const chart = createChart(el, {
      height,
      layout: {
        background: { type: ColorType.Solid, color: "#0d121b" },
        textColor: "#94a3b8",
        fontSize: 11,
      },
      grid: {
        vertLines: { color: "#182030" },
        horzLines: { color: "#182030" },
      },
      rightPriceScale: { borderColor: "#1e293b" },
      timeScale: { borderColor: "#1e293b" },
    });
    const s1 = chart.addSeries(LineSeries, {
      color: "#f59e0b",
      lineWidth: 2,
      title: primaryLabel,
    });
    const s2 = chart.addSeries(LineSeries, {
      color: "#38bdf8",
      lineWidth: 2,
      title: secondaryLabel ?? "",
    });
    chartRef.current = chart;
    s1Ref.current = s1;
    s2Ref.current = s2;

    const ro = new ResizeObserver((entries) => {
      for (const e of entries) {
        if (e.contentRect.width > 0) {
          chart.applyOptions({ width: Math.floor(e.contentRect.width) });
        }
      }
    });
    ro.observe(el);
    return () => {
      ro.disconnect();
      chart.remove();
    };
  }, [height, primaryLabel, secondaryLabel]);

  useEffect(() => {
    s1Ref.current?.setData(
      primarySeries.map((p) => ({ time: p.date, value: Number(p.nav.toFixed(4)) })),
    );
    if (secondarySeries && secondarySeries.length > 0) {
      s2Ref.current?.setData(
        secondarySeries.map((p) => ({ time: p.date, value: Number(p.nav.toFixed(4)) })),
      );
    } else {
      s2Ref.current?.setData([]);
    }
    chartRef.current?.timeScale().fitContent();
  }, [primarySeries, secondarySeries]);

  return (
    <div
      ref={containerRef}
      className="w-full rounded border border-slate-800 bg-[#0d121b]"
      style={{ minHeight: height }}
    />
  );
}
