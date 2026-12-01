import { useEffect, useRef } from "react";
import {
  CandlestickSeries,
  ColorType,
  HistogramSeries,
  LineSeries,
  LineStyle,
  createChart,
  type IChartApi,
  type IPriceLine,
  type ISeriesApi,
  type Time,
  type UTCTimestamp,
} from "lightweight-charts";
import type { ChartCandle, TradePlan } from "../../ipc/types";

export interface OverlayLine {
  id: string;
  label: string;
  price: number;
  color: string;
}

export interface CompareSeriesItem {
  symbol: string;
  name: string;
  color: string;
  candles: ChartCandle[];
}

interface TradingChartProps {
  candles: ChartCandle[];
  period?: string;
  primaryLabel?: string;
  activePlans?: TradePlan[];
  overlays?: OverlayLine[];
  compareSeries?: CompareSeriesItem[];
  height?: number;
}

function dedupeCandles(raw: ChartCandle[]): ChartCandle[] {
  const seen = new Set<string>();
  return raw.filter((c) => {
    const k = String(toChartTime(c.time));
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

function toChartTime(raw: string): Time {
  if (/^\d{4}-\d{2}-\d{2}$/.test(raw)) {
    return raw;
  }
  const normalized = raw.includes("T") ? raw : raw.replace(" ", "T") + ":00Z";
  const ms = Date.parse(normalized);
  return Math.floor((Number.isFinite(ms) ? ms : Date.now()) / 1000) as UTCTimestamp;
}

export function TradingChart({
  candles,
  period = "",
  primaryLabel = "主标的",
  activePlans = [],
  overlays = [],
  compareSeries = [],
  height = 360,
}: TradingChartProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const chartRef = useRef<IChartApi | null>(null);
  const candleSeriesRef = useRef<ISeriesApi<"Candlestick"> | null>(null);
  const volSeriesRef = useRef<ISeriesApi<"Histogram"> | null>(null);
  const ma5SeriesRef = useRef<ISeriesApi<"Line"> | null>(null);
  const ma20SeriesRef = useRef<ISeriesApi<"Line"> | null>(null);
  const compareLinesRef = useRef<ISeriesApi<"Line">[]>([]);
  const priceLinesRef = useRef<IPriceLine[]>([]);
  const lastFitKeyRef = useRef<string>("");
  const isMultiStock = compareSeries.length > 0;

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
      rightPriceScale: {
        borderColor: "#1e293b",
      },
      timeScale: {
        borderColor: "#1e293b",
        timeVisible: false,
        secondsVisible: false,
        rightOffset: 3,
      },
      localization: {
        locale: "zh-CN",
        dateFormat: "yyyy-MM-dd",
      },
      crosshair: {
        vertLine: { color: "#475569", style: LineStyle.Dashed },
        horzLine: { color: "#475569", style: LineStyle.Dashed },
      },
    });

    const candleSeries = chart.addSeries(CandlestickSeries, {
      upColor: "#ef4444", // A股红涨
      downColor: "#10b981", // A股绿跌
      borderUpColor: "#ef4444",
      borderDownColor: "#10b981",
      wickUpColor: "#ef4444",
      wickDownColor: "#10b981",
      priceFormat: {
        type: "custom",
        minMove: 0.01,
        formatter: (p: number) => `¥${p.toFixed(2)}`,
      },
    });
    candleSeries.priceScale().applyOptions({
      scaleMargins: { top: 0.08, bottom: 0.24 },
    });

    const volSeries = chart.addSeries(HistogramSeries, {
      priceFormat: { type: "volume" },
      priceScaleId: "",
      lastValueVisible: false,
      priceLineVisible: false,
    });
    volSeries.priceScale().applyOptions({
      scaleMargins: { top: 0.8, bottom: 0 },
    });

    const ma5Series = chart.addSeries(LineSeries, {
      color: "#f59e0b",
      lineWidth: 1,
      priceLineVisible: false,
      lastValueVisible: false,
    });

    const ma20Series = chart.addSeries(LineSeries, {
      color: "#38bdf8",
      lineWidth: 1,
      priceLineVisible: false,
      lastValueVisible: false,
    });

    chartRef.current = chart;
    candleSeriesRef.current = candleSeries;
    volSeriesRef.current = volSeries;
    ma5SeriesRef.current = ma5Series;
    ma20SeriesRef.current = ma20Series;

    const observer = new ResizeObserver((entries) => {
      for (const entry of entries) {
        if (entry.contentRect.width > 0) {
          chart.applyOptions({ width: Math.floor(entry.contentRect.width) });
        }
      }
    });
    observer.observe(el);

    return () => {
      observer.disconnect();
      chart.remove();
      chartRef.current = null;
      candleSeriesRef.current = null;
      compareLinesRef.current = [];
      priceLinesRef.current = [];
    };
  }, [height]);

  useEffect(() => {
    const chart = chartRef.current;
    const cs = candleSeriesRef.current;
    const vs = volSeriesRef.current;
    const m5 = ma5SeriesRef.current;
    const m20 = ma20SeriesRef.current;
    if (!chart || !cs || !vs || !m5 || !m20) return;

    for (const oldLineSeries of compareLinesRef.current) {
      chart.removeSeries(oldLineSeries);
    }
    compareLinesRef.current = [];

    const uniqueCandles = dedupeCandles(candles);

    if (isMultiStock) {
      cs.setData([]);
      vs.setData([]);
      m5.setData([]);
      m20.setData([]);
      const pctFmt = (p: number) => `${p >= 0 ? "+" : ""}${p.toFixed(2)}%`;
      cs.applyOptions({
        visible: false,
        priceFormat: { type: "custom", minMove: 0.01, formatter: pctFmt },
      });
      vs.applyOptions({ visible: false });
      m5.applyOptions({ visible: false });
      m20.applyOptions({ visible: false });
      chart.applyOptions({
        localization: { locale: "zh-CN", dateFormat: "yyyy-MM-dd", priceFormatter: pctFmt },
      });

      const allStocks = [
        { symbol: "PRIMARY", name: primaryLabel, color: "#ef4444", candles: uniqueCandles },
        ...compareSeries.map((item) => ({
          ...item,
          candles: dedupeCandles(item.candles),
        })),
      ].filter((s) => s.candles.length > 0);

      let commonBaseTs: string | null = null;
      if (allStocks.length > 1) {
        const sets = allStocks.map((s) => new Set(s.candles.map((c) => c.time)));
        const shared = allStocks[0].candles
          .map((c) => c.time)
          .filter((t) => sets.every((set) => set.has(t)));
        if (shared.length > 0) {
          commonBaseTs = shared[0];
        }
      }

      let hasIntraday = false;
      allStocks.forEach((stock, idx) => {
        if (stock.candles.some((c) => !/^\d{4}-\d{2}-\d{2}$/.test(c.time))) {
          hasIntraday = true;
        }
        const aligned = commonBaseTs
          ? stock.candles.filter((c) => c.time >= commonBaseTs!)
          : stock.candles;
        const seriesCandles = aligned.length > 0 ? aligned : stock.candles;
        const baseClose = seriesCandles[0]?.close ?? 0;
        if (baseClose <= 0) return;

        const line = chart.addSeries(LineSeries, {
          color: stock.color,
          lineWidth: 2,
          title: stock.name,
          priceLineVisible: false,
          lastValueVisible: true,
          priceFormat: {
            type: "custom",
            minMove: 0.01,
            formatter: (p: number) => `${p >= 0 ? "+" : ""}${p.toFixed(2)}%`,
          },
        });
        line.setData(
          seriesCandles.map((c) => ({
            time: toChartTime(c.time),
            value: Number((((c.close - baseClose) / baseClose) * 100).toFixed(2)),
          })),
        );
        if (idx === 0) {
          line.priceScale().applyOptions({
            scaleMargins: { top: 0.08, bottom: 0.08 },
          });
          line.createPriceLine({
            price: 0,
            color: "#334155",
            lineWidth: 1,
            lineStyle: LineStyle.Dashed,
            axisLabelVisible: false,
            title: "",
          });
        }
        compareLinesRef.current.push(line);
      });

      chart.timeScale().applyOptions({ timeVisible: hasIntraday });
      const multiFitKey = `cmp|${period}|${hasIntraday}|${compareSeries.map((s) => `${s.symbol}:${s.candles[0]?.time ?? ""}`).join(",")}`;
      if (multiFitKey !== lastFitKeyRef.current) {
        lastFitKeyRef.current = multiFitKey;
        chart.timeScale().fitContent();
      }
      return;
    }

    const yuanFmt = (p: number) => `¥${p.toFixed(2)}`;
    cs.applyOptions({
      visible: true,
      priceFormat: { type: "custom", minMove: 0.01, formatter: yuanFmt },
    });
    vs.applyOptions({ visible: true });
    m5.applyOptions({ visible: true });
    m20.applyOptions({ visible: true });
    chart.applyOptions({
      localization: { locale: "zh-CN", dateFormat: "yyyy-MM-dd", priceFormatter: yuanFmt },
    });
    cs.priceScale().applyOptions({
      scaleMargins: { top: 0.08, bottom: 0.24 },
    });

    cs.setData(
      uniqueCandles.map((c) => ({
        time: toChartTime(c.time),
        open: c.open,
        high: c.high,
        low: c.low,
        close: c.close,
      })),
    );

    vs.setData(
      uniqueCandles.map((c) => ({
        time: toChartTime(c.time),
        value: c.volume,
        color: c.close >= c.open ? "rgba(239,68,68,0.35)" : "rgba(16,185,129,0.35)",
      })),
    );

    m5.setData(
      uniqueCandles
        .filter((c) => c.ma5 != null)
        .map((c) => ({ time: toChartTime(c.time), value: c.ma5! })),
    );

    m20.setData(
      uniqueCandles
        .filter((c) => c.ma20 != null)
        .map((c) => ({ time: toChartTime(c.time), value: c.ma20! })),
    );

    const hasIntraday = uniqueCandles.some((c) => !/^\d{4}-\d{2}-\d{2}$/.test(c.time));
    chart.timeScale().applyOptions({ timeVisible: hasIntraday });
    const singleFitKey = `single|${primaryLabel}|${period}|${hasIntraday}|${uniqueCandles.length > 0}`;
    if (singleFitKey !== lastFitKeyRef.current) {
      lastFitKeyRef.current = singleFitKey;
      const defaultWindowByPeriod: Record<string, number> = {
        "1m": 120,
        "5m": 56,
        "15m": 64,
        "60m": 80,
        "1d": 90,
        "1w": 90,
      };
      const defaultWindow = defaultWindowByPeriod[period];
      if (defaultWindow && uniqueCandles.length > defaultWindow) {
        chart.timeScale().setVisibleLogicalRange({
          from: uniqueCandles.length - defaultWindow,
          to: uniqueCandles.length + 2,
        });
      } else {
        chart.timeScale().fitContent();
      }
    }
  }, [candles, period, primaryLabel, compareSeries, isMultiStock]);

  useEffect(() => {
    const cs = candleSeriesRef.current;
    if (!cs) return;
    for (const oldLine of priceLinesRef.current) {
      cs.removePriceLine(oldLine);
    }
    priceLinesRef.current = [];
    if (isMultiStock) return;

    for (const plan of activePlans) {
      priceLinesRef.current.push(
        cs.createPriceLine({
          price: plan.entry_high,
          color: "#38bdf8",
          lineWidth: 1,
          lineStyle: LineStyle.Dashed,
          axisLabelVisible: true,
          title: `计划买点 ${plan.entry_high.toFixed(2)}`,
        }),
      );
      priceLinesRef.current.push(
        cs.createPriceLine({
          price: plan.stop_loss,
          color: "#10b981",
          lineWidth: 2,
          lineStyle: LineStyle.Solid,
          axisLabelVisible: true,
          title: `止损线 ${plan.stop_loss.toFixed(2)}`,
        }),
      );
      for (const tp of plan.take_profits ?? []) {
        priceLinesRef.current.push(
          cs.createPriceLine({
            price: tp.target_price,
            color: "#f59e0b",
            lineWidth: 1,
            lineStyle: LineStyle.Dotted,
            axisLabelVisible: true,
            title: `止盈 ${tp.target_price.toFixed(2)}`,
          }),
        );
      }
    }

    for (const ov of overlays) {
      priceLinesRef.current.push(
        cs.createPriceLine({
          price: ov.price,
          color: ov.color,
          lineWidth: 1,
          lineStyle: LineStyle.LargeDashed,
          axisLabelVisible: true,
          title: ov.label,
        }),
      );
    }
  }, [activePlans, overlays, isMultiStock]);

  return (
    <div
      ref={containerRef}
      className="w-full rounded border border-slate-800 bg-[#0d121b]"
      style={{ minHeight: height }}
    />
  );
}
