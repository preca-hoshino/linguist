import {
  Database,
  GitCommitHorizontal,
  HardDrive,
  Zap,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "@/components/ui/badge";
import { Card, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";
import { formatBytes, formatCompactNumber, formatMs } from "../../api";
import { useMonitoringColors } from "../../palette";
import type { RuntimeMonitoringResponse, StorageMonitoringResponse } from "../../types";
import { ChartCard } from "../chart-card";
import { ComboChart } from "../charts/combo-chart";
import { DonutChart } from "../charts/donut-chart";
import { HorizontalBarChart } from "../charts/horizontal-bar-chart";
import { LineAreaChart } from "../charts/line-area-chart";
import { SectionGroup } from "../section-group";
import { StatKpiCard } from "../stat-kpi-card";

interface StorageViewProps {
  runtime: RuntimeMonitoringResponse | null;
  storage: StorageMonitoringResponse | null;
  loading: boolean;
}

const SYNC_ID = "monitoring-storage";

export function StorageView({ runtime, storage, loading }: StorageViewProps) {
  const { t } = useTranslation();
  const colors = useMonitoringColors();

  const snap = runtime?.snapshot;
  const samples = runtime?.samples ?? [];
  const pg = storage?.postgres;
  const redis = storage?.redis;
  const srv = redis?.server ?? null;
  const catalog = storage?.catalog;
  const lq = storage?.logQueue;

  const pgPoolSize = pg?.poolSize ?? snap?.pgPoolSize ?? 0;
  const pgPoolIdle = pg?.poolIdle ?? snap?.pgPoolIdle ?? 0;
  const pgPoolMax = pg?.poolMax ?? snap?.pgPoolMax ?? 0;
  const pgActive = Math.max(0, pgPoolSize - pgPoolIdle);
  const pgPoolPct = pgPoolMax > 0 ? Math.min(100, (pgActive / pgPoolMax) * 100) : 0;

  const queueDepth = lq?.queueDepth ?? snap?.logQueueDepth ?? 0;
  const queueCap = lq?.queueCapacity ?? snap?.logQueueCapacity ?? 1024;
  const queuePct = queueCap > 0 ? Math.min(100, (queueDepth / queueCap) * 100) : 0;

  const hasPgSamples = samples.some(
    (s) => s.hasData !== false && (s.pgActive > 0 || s.pgIdle > 0 || s.logQueueDepth > 0),
  );
  const hasRedisSamples = samples.some(
    (s) =>
      s.hasData !== false &&
      (s.redisHitsRps > 0 ||
        s.redisMissesRps > 0 ||
        s.redisWritesRps > 0 ||
        s.redisAvgLatencyMs > 0 ||
        s.redisErrors > 0),
  );

  const redisEnabled = redis?.enabled ?? snap?.redisEnabled ?? false;
  const redisConnected = redis?.connected ?? snap?.redisConnected ?? false;
  const redisLatencyMs = redis?.lastLatencyMs ?? snap?.redisLastLatencyMs ?? 0;
  const redisHitRate =
    srv && srv.keyspaceHits + srv.keyspaceMisses > 0
      ? srv.serverHitRate
      : (redis?.hitRate ?? snap?.redisHitRate ?? 0);

  const catalogSynced = catalog ? catalog.synced : true;

  const redisKpiValue = !redisEnabled
    ? t("monitoring.storage.redisDisabled")
    : redisConnected
      ? srv
        ? formatBytes(srv.usedMemoryBytes)
        : t("monitoring.storage.redisConnected")
      : t("monitoring.storage.redisDisconnected");

  const pgConnSlices = pg
    ? [
        {
          key: "active",
          label: t("monitoring.storage.pg.connActive"),
          value: pg.activeConnections,
          color: colors.token("blue"),
        },
        {
          key: "idle",
          label: t("monitoring.storage.pg.connIdle"),
          value: pg.idleConnections,
          color: colors.token("teal"),
        },
        {
          key: "idleInTx",
          label: t("monitoring.storage.pg.connIdleInTx"),
          value: pg.idleInTxConnections,
          color: colors.token("amber"),
        },
        {
          key: "other",
          label: t("monitoring.storage.pg.connOther"),
          value: pg.otherConnections,
          color: colors.token("neutral"),
        },
      ].filter((s) => s.value > 0)
    : [];

  const pgSystemBytes = pg
    ? Math.max(0, pg.databaseSizeBytes - pg.totalTableBytes - pg.totalIndexBytes)
    : 0;
  const pgSpaceSlices = pg
    ? [
        {
          key: "table",
          label: t("monitoring.storage.pg.spaceTable"),
          value: pg.totalTableBytes,
          color: colors.token("blue"),
        },
        {
          key: "index",
          label: t("monitoring.storage.pg.spaceIndex"),
          value: pg.totalIndexBytes,
          color: colors.token("indigo"),
        },
        {
          key: "system",
          label: t("monitoring.storage.pg.spaceSystem"),
          value: pgSystemBytes,
          color: colors.token("neutral"),
        },
      ].filter((s) => s.value > 0)
    : [];

  const pgScanSlices = pg
    ? [
        {
          key: "idx",
          label: t("monitoring.storage.pg.scanIndex"),
          value: pg.totalIdxScans,
          color: colors.token("emerald"),
        },
        {
          key: "seq",
          label: t("monitoring.storage.pg.scanSeq"),
          value: pg.totalSeqScans,
          color: colors.token("amber"),
        },
      ].filter((s) => s.value > 0)
    : [];

  const redisOtherMem = srv
    ? Math.max(
        0,
        srv.usedMemoryBytes -
          srv.usedMemoryDatasetBytes -
          srv.usedMemoryOverheadBytes -
          srv.usedMemoryLuaBytes,
      )
    : 0;
  const redisMemSlices = srv
    ? [
        {
          key: "dataset",
          label: t("monitoring.storage.redis.memDataset"),
          value: srv.usedMemoryDatasetBytes,
          color: colors.token("blue"),
        },
        {
          key: "overhead",
          label: t("monitoring.storage.redis.memOverhead"),
          value: srv.usedMemoryOverheadBytes,
          color: colors.token("amber"),
        },
        {
          key: "lua",
          label: t("monitoring.storage.redis.memLua"),
          value: srv.usedMemoryLuaBytes,
          color: colors.token("indigo"),
        },
        {
          key: "other",
          label: t("monitoring.storage.redis.memOther"),
          value: redisOtherMem,
          color: colors.token("neutral"),
        },
      ].filter((s) => s.value > 0)
    : redis
      ? [
          {
            key: "hits",
            label: t("monitoring.runtime.series.redisHits"),
            value: redis.hits,
            color: colors.token("emerald"),
          },
          {
            key: "misses",
            label: t("monitoring.runtime.series.redisMisses"),
            value: redis.misses,
            color: colors.token("amber"),
          },
          {
            key: "writes",
            label: t("monitoring.runtime.series.redisWrites"),
            value: redis.writes,
            color: colors.token("blue"),
          },
          {
            key: "errors",
            label: t("monitoring.errorsLabel"),
            value: redis.errors,
            color: colors.token("rose"),
          },
        ].filter((s) => s.value > 0)
      : [];

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <StatKpiCard
          loading={loading}
          title={t("monitoring.storage.kpi.pgPool")}
          value={`${pgActive} / ${pgPoolSize}`}
          progress={{
            value: pgPoolPct,
            tone: pgPoolPct >= 85 ? "red" : pgPoolPct >= 60 ? "amber" : "green",
            leftLabel: t("monitoring.storage.kpi.poolUtil"),
            rightLabel: `${pgPoolPct.toFixed(0)}%`,
          }}
          splitItems={[
            { label: t("monitoring.storage.kpi.poolMax"), value: String(pgPoolMax) },
            {
              label: t("monitoring.storage.kpi.serverConns"),
              value: pg ? `${pg.activeConnections}/${pg.totalConnections}` : "—",
            },
            { label: "PG", value: pg?.version ? `v${pg.version}` : "—" },
          ]}
          helpText={t("monitoring.storage.kpi.pgPoolHelp")}
          icon={<Database className="size-4" />}
        />

        <StatKpiCard
          loading={loading}
          title={t("monitoring.storage.kpi.pgSize")}
          value={pg ? formatBytes(pg.databaseSizeBytes) : "—"}
          progress={{
            value: Math.min(100, pg?.cacheHitRatio ?? 0),
            tone: (pg?.cacheHitRatio ?? 100) < 90 ? "amber" : "green",
            leftLabel: t("monitoring.storage.kpi.cacheHit"),
            rightLabel: pg ? `${pg.cacheHitRatio.toFixed(1)}%` : "—",
          }}
          splitItems={[
            { label: t("monitoring.storage.kpi.dbName"), value: pg?.databaseName || "—" },
            { label: t("monitoring.storage.kpi.tableCount"), value: pg ? String(pg.totalTables) : "—" },
            { label: t("monitoring.storage.kpi.deadlocks"), value: pg ? String(pg.deadlocks) : "—" },
          ]}
          helpText={t("monitoring.storage.kpi.pgSizeHelp")}
          icon={<HardDrive className="size-4" />}
        />

        <StatKpiCard
          loading={loading}
          title={t("monitoring.storage.kpi.catalogSync")}
          value={catalog ? `r${catalog.loadedRevision}` : `r${snap?.catalogRevision ?? 0}`}
          progress={{
            value: queuePct,
            tone: queuePct >= 75 || (lq?.dropped ?? 0) > 0 ? "red" : queuePct >= 40 ? "amber" : "green",
            leftLabel: t("monitoring.runtime.kpi.logQueue"),
            rightLabel: `${queueDepth}/${queueCap}`,
          }}
          splitItems={[
            {
              label: t("monitoring.storage.kpi.dbRev"),
              value: catalog ? `r${catalog.revision}` : "—",
            },
            {
              label: t("monitoring.storage.kpi.persisted"),
              value: formatCompactNumber(lq?.persisted ?? snap?.logPersisted ?? 0),
            },
            {
              label: t("monitoring.runtime.kpi.dropped"),
              value: String(lq?.dropped ?? snap?.logDropped ?? 0),
            },
          ]}
          helpText={t("monitoring.storage.kpi.catalogSyncHelp")}
          tone={!catalogSynced || (lq?.dropped ?? 0) > 0 ? "red" : "green"}
          icon={<GitCommitHorizontal className="size-4" />}
        />

        <StatKpiCard
          loading={loading}
          title={t("monitoring.storage.kpi.redisStatus")}
          value={redisKpiValue}
          exactValue={
            srv
              ? `Redis v${srv.serverVersion} · ${redis?.keyPrefix || "linguist"}`
              : undefined
          }
          progress={
            redisEnabled
              ? {
                  value: Math.min(100, redisHitRate),
                  tone: !redisConnected ? "red" : redisHitRate < 50 ? "amber" : "green",
                  leftLabel: t("monitoring.storage.kpi.hitRate"),
                  rightLabel: `${redisHitRate.toFixed(1)}%`,
                }
              : undefined
          }
          splitItems={
            redisEnabled
              ? [
                  { label: t("monitoring.storage.kpi.latency"), value: `${redisLatencyMs.toFixed(2)} ms` },
                  { label: t("monitoring.storage.kpi.keys"), value: srv ? formatCompactNumber(srv.totalKeys) : "—" },
                  {
                    label: t("monitoring.storage.kpi.clients"),
                    value: srv ? String(srv.connectedClients) : "—",
                  },
                ]
              : [{ label: t("monitoring.storage.kpi.mode"), value: t("monitoring.storage.redisDisabled") }]
          }
          helpText={t("monitoring.storage.kpi.redisStatusHelp")}
          tone={!redisEnabled ? "default" : redisConnected ? "green" : "red"}
          icon={<Zap className="size-4" />}
        />
      </div>

      <SectionGroup
        title={t("monitoring.storage.sections.pgRuntimeTitle")}
        subtitle={t("monitoring.storage.sections.pgRuntimeSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.runtime.charts.pgAndQueue")}
          helpText={t("monitoring.runtime.charts.pgAndQueueHelp")}
          loading={loading && samples.length === 0}
          empty={!hasPgSamples}
        >
          <LineAreaChart
            syncId={SYNC_ID}
            data={samples.map((s) => ({
              label: s.label,
              values: s.hasData !== false
                ? {
                    pgActive: s.pgActive,
                    pgIdle: s.pgIdle,
                    queue: s.logQueueDepth,
                  }
                : {},
            }))}
            series={[
              { key: "pgActive", label: t("monitoring.runtime.series.pgActive"), color: colors.token("blue"), area: true },
              { key: "pgIdle", label: t("monitoring.runtime.series.pgIdle"), color: colors.token("teal") },
              { key: "queue", label: t("monitoring.runtime.series.logQueue"), color: colors.token("amber") },
            ]}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.storage.charts.pgConnDist")}
          helpText={t("monitoring.storage.charts.pgConnDistHelp")}
          loading={loading && !pg}
          empty={pgConnSlices.length === 0}
        >
          <DonutChart
            slices={pgConnSlices}
            centerLabel={
              pg
                ? t("monitoring.storage.pg.connCenter", { max: pg.maxConnections })
                : t("monitoring.storage.pg.connCenterFallback")
            }
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.storage.sections.pgStorageTitle")}
        subtitle={t("monitoring.storage.sections.pgStorageSub")}
        columns={2}
      >
        <ChartCard
          title={t("monitoring.storage.charts.topTables")}
          helpText={t("monitoring.storage.charts.topTablesHelp")}
          loading={loading && !pg}
          empty={(pg?.topTables.length ?? 0) === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={(pg?.topTables ?? []).map((tbl, idx) => ({
              key: tbl.tableName,
              label: tbl.tableName,
              leading: (
                <div className="min-w-0">
                  <div className="mono truncate text-xs font-semibold text-foreground" title={tbl.tableName}>
                    {tbl.tableName}
                  </div>
                  <div className="mono truncate text-[11px] text-muted-foreground">
                    {t("monitoring.storage.pg.tableDetail", {
                      rows: formatCompactNumber(tbl.rowEstimate),
                      data: formatBytes(tbl.tableBytes),
                      index: formatBytes(tbl.indexBytes),
                    })}
                  </div>
                </div>
              ),
              value: tbl.totalBytes,
              color: colors.entity(`pg-table-${idx}-${tbl.tableName}`),
            }))}
            formatValue={formatBytes}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.storage.charts.pgSpaceMix")}
          helpText={t("monitoring.storage.charts.pgSpaceMixHelp")}
          loading={loading && !pg}
          empty={pgSpaceSlices.length === 0}
        >
          <DonutChart
            slices={pgSpaceSlices}
            centerLabel={t("monitoring.storage.pg.spaceCenter")}
            formatValue={formatBytes}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.storage.charts.topWriteTables")}
          helpText={t("monitoring.storage.charts.topWriteTablesHelp")}
          loading={loading && !pg}
          empty={(pg?.topWriteTables.length ?? 0) === 0}
        >
          <HorizontalBarChart
            showRank
            showShare
            items={(pg?.topWriteTables ?? []).map((tbl, idx) => ({
              key: tbl.tableName,
              label: tbl.tableName,
              leading: (
                <div className="min-w-0">
                  <div className="mono truncate text-xs font-semibold text-foreground" title={tbl.tableName}>
                    {tbl.tableName}
                  </div>
                  <div className="mono truncate text-[11px] text-muted-foreground">
                    {t("monitoring.storage.pg.writeDetail", {
                      ins: formatCompactNumber(tbl.inserts),
                      upd: formatCompactNumber(tbl.updates),
                      del: formatCompactNumber(tbl.deletes),
                      dead: formatCompactNumber(tbl.deadTuples),
                    })}
                  </div>
                </div>
              ),
              value: tbl.totalWrites,
              color: colors.entity(`pg-write-${idx}-${tbl.tableName}`),
            }))}
            formatValue={formatCompactNumber}
          />
        </ChartCard>

        <ChartCard
          title={t("monitoring.storage.charts.pgScanMix")}
          helpText={t("monitoring.storage.charts.pgScanMixHelp")}
          loading={loading && !pg}
          empty={pgScanSlices.length === 0}
        >
          <DonutChart
            slices={pgScanSlices}
            centerLabel={t("monitoring.storage.pg.scanCenter")}
            formatValue={formatCompactNumber}
          />
        </ChartCard>
      </SectionGroup>

      <SectionGroup
        title={t("monitoring.storage.sections.redisTitle")}
        subtitle={t("monitoring.storage.sections.redisSub")}
        columns={2}
      >
        {!redisEnabled ? (
          <Card className="md:col-span-2">
            <CardHeader className="flex flex-row items-center justify-between space-y-0">
              <div>
                <CardTitle className="text-base">{t("monitoring.storage.redis.disabledTitle")}</CardTitle>
                <CardDescription>{t("monitoring.storage.redis.disabledDesc")}</CardDescription>
              </div>
              <Badge variant="outline">{t("monitoring.storage.redisDisabled")}</Badge>
            </CardHeader>
          </Card>
        ) : (
          <>
            <ChartCard
              title={t("monitoring.runtime.charts.redisTrend")}
              helpText={t("monitoring.runtime.charts.redisTrendHelp")}
              loading={loading && samples.length === 0}
              empty={!hasRedisSamples}
            >
              <LineAreaChart
                syncId={SYNC_ID}
                data={samples.map((s) => ({
                  label: s.label,
                  values: s.hasData !== false
                    ? {
                        hits: s.redisHitsRps,
                        misses: s.redisMissesRps,
                        writes: s.redisWritesRps,
                      }
                    : {},
                }))}
                series={[
                  { key: "hits", label: t("monitoring.runtime.series.redisHits"), color: colors.token("emerald"), area: true },
                  { key: "misses", label: t("monitoring.runtime.series.redisMisses"), color: colors.token("amber") },
                  { key: "writes", label: t("monitoring.runtime.series.redisWrites"), color: colors.token("blue") },
                ]}
                formatValue={(v) => `${v.toFixed(2)}/s`}
              />
            </ChartCard>

            <ChartCard
              title={t("monitoring.storage.charts.redisLatencyErrors")}
              helpText={t("monitoring.storage.charts.redisLatencyErrorsHelp")}
              loading={loading && samples.length === 0}
              empty={!hasRedisSamples}
            >
              <ComboChart
                syncId={SYNC_ID}
                data={samples.map((s) => ({
                  label: s.label,
                  barValue: s.hasData !== false ? s.redisErrors : 0,
                  lineValue: s.hasData !== false ? s.redisAvgLatencyMs : null,
                }))}
                barLabel={t("monitoring.errorsLabel")}
                lineLabel={t("monitoring.storage.redis.avgLatency")}
                barColor={colors.token("rose")}
                lineColor={colors.token("indigo")}
                formatBar={formatCompactNumber}
                formatLine={formatMs}
              />
            </ChartCard>

            <ChartCard
              title={t("monitoring.storage.charts.redisTopCommands")}
              helpText={t("monitoring.storage.charts.redisTopCommandsHelp")}
              loading={loading && !redis}
              empty={(srv?.topCommands.length ?? 0) === 0}
            >
              <HorizontalBarChart
                showRank
                showShare
                items={(srv?.topCommands ?? []).map((cmd, idx) => ({
                  key: cmd.command,
                  label: cmd.command,
                  leading: (
                    <div className="min-w-0">
                      <div className="mono truncate text-xs font-semibold text-foreground" title={cmd.command}>
                        {cmd.command}
                      </div>
                      <div className="mono truncate text-[11px] text-muted-foreground">
                        {t("monitoring.storage.redis.cmdDetail", {
                          latency: cmd.avgLatencyMs.toFixed(3),
                          failed: formatCompactNumber(cmd.failedCalls),
                        })}
                      </div>
                    </div>
                  ),
                  value: cmd.calls,
                  color: colors.entity(`redis-cmd-${idx}-${cmd.command}`),
                }))}
                formatValue={formatCompactNumber}
              />
            </ChartCard>

            <ChartCard
              title={
                srv
                  ? t("monitoring.storage.charts.redisMemMix")
                  : t("monitoring.storage.charts.redisOpsMix")
              }
              helpText={
                srv
                  ? t("monitoring.storage.charts.redisMemMixHelp")
                  : t("monitoring.storage.charts.redisOpsMixHelp")
              }
              loading={loading && !redis}
              empty={redisMemSlices.length === 0}
            >
              <DonutChart
                slices={redisMemSlices}
                centerLabel={
                  srv
                    ? t("monitoring.storage.redis.memCenter")
                    : t("monitoring.storage.redis.opsCenter")
                }
                formatValue={srv ? formatBytes : formatCompactNumber}
              />
            </ChartCard>
          </>
        )}
      </SectionGroup>
    </div>
  );
}
