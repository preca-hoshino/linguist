import { AvailabilityAction, CircuitBadge, HealthBar } from "./health-history";
import { Link } from "react-router";
import {
  Boxes,
  MoreVertical,
  Pencil,
  Trash2,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "@/lib/utils";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardFooter, CardHeader } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { catalogDetailPath, catalogPath, type CatalogResource, type ListItems } from "../types";
import { MODEL_TYPE_LIST } from "../model-types";
import { ModelTypeBadge } from "./model-type-tabs";
import {
  CatalogEntityCell,
  ParentEntityLinkCell,
  ScriptChainSummary,
  ShortHashBadge,
  TagsCell,
} from "./catalog-cells";

interface CatalogCardProps<K extends CatalogResource> {
  resource: K;
  item: ListItems[K];
  detailTo: string;
  editTo: string;
  editScriptsTo?: string;
  selected: boolean;
  onSelectedChange: (checked: boolean) => void;
  onToggleEnabled: () => void;
  onDelete: () => void;
  isBusy?: boolean;
}

export function CatalogCard<K extends CatalogResource>({
  resource,
  item,
  detailTo,
  editTo,
  editScriptsTo,
  selected,
  onSelectedChange,
  onToggleEnabled,
  onDelete,
  isBusy = false,
}: CatalogCardProps<K>) {
  const { t } = useTranslation();

  const childModelsTo =
    resource === "providers"
      ? catalogPath("provider-models", { provider_id: item.id })
      : resource === "projects"
        ? catalogPath("project-models", { project_id: item.id })
        : null;

  const modelCount = "modelCount" in item ? item.modelCount : null;

  const parentInfo =
    resource === "provider-models" && "providerId" in item
      ? {
          label: t("catalog.columns.parentProvider"),
          id: item.providerId,
          slug: item.providerSlug,
          name: item.providerName,
          icon: item.providerIcon,
          to: catalogDetailPath("providers", item.providerId),
        }
      : resource === "project-models" && "projectId" in item
        ? {
            label: t("catalog.columns.parentProject"),
            id: item.projectId,
            slug: item.projectSlug,
            name: item.projectName,
            icon: item.projectIcon,
            to: catalogDetailPath("projects", item.projectId),
          }
        : null;

  return (
    <Card
      className={cn(
        "flex flex-col justify-between gap-3 py-4 transition-colors",
        selected && "border-primary ring-1 ring-primary/20",
      )}
    >
      <CardHeader className="flex flex-row items-start justify-between gap-2 px-4 pb-0">
        <div className="flex min-w-0 flex-1 items-start gap-2.5">
          <Checkbox
            checked={selected}
            onCheckedChange={(value) => {
              onSelectedChange(!!value);
            }}
            aria-label={t("table.selectRow")}
            className="mt-1 shrink-0"
          />
          <div className="min-w-0 flex-1">
            <CatalogEntityCell
              id={item.id}
              slug={item.slug}
              name={item.name}
              icon={item.icon}
              detailTo={detailTo}
            />
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          <CircuitBadge id={item.id} enabled={item.enabled} />
          <DropdownMenu modal={false}>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon" className="size-8" aria-label={t("common.actions")}>
                <MoreVertical className="size-4" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="w-44">
              <DropdownMenuItem asChild>
                <Link state="catalog-row" to={editTo}>
                  <Pencil className="size-4" />
                  <span>{t("catalog.actions.edit")}</span>
                </Link>
              </DropdownMenuItem>
              <AvailabilityAction item={item} busy={isBusy} toggle={onToggleEnabled} />
              <DropdownMenuSeparator />
              <DropdownMenuItem variant="destructive" disabled={isBusy} onClick={onDelete}>
                <Trash2 className="size-4" />
                <span>{t("catalog.actions.delete")}</span>
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </CardHeader>

      <CardContent className="space-y-3 px-4 py-0">
        {(resource === "providers" || resource === "projects") && <HealthBar id={item.id} />}
        <div className="flex flex-wrap items-center justify-between gap-2">
          <ShortHashBadge id={item.id} />
          <div className="flex flex-wrap items-center gap-1.5">
            {resource === "provider-models" && "modelType" in item ? (
              <ModelTypeBadge type={item.modelType} compact />
            ) : null}
            {resource === "project-models" && "modelType" in item ? (
              <ModelTypeBadge type={item.modelType} compact showEndpoint />
            ) : null}
            {resource === "routes" && "modelType" in item ? (
              <>
                <ModelTypeBadge type={item.modelType ?? null} compact />
                {item.position !== null ? (
                  <Badge variant="outline" className="mono text-[11px] font-normal">
                    #{item.position}
                  </Badge>
                ) : null}
              </>
            ) : null}
          </div>
        </div>

        {resource === "projects" &&
        "modelTypes" in item &&
        item.modelTypes ? (
          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
            {MODEL_TYPE_LIST.filter((mt) => (item.modelTypes?.[mt] ?? 0) > 0).map((mt) => (
              <ModelTypeBadge key={mt} type={mt} compact />
            ))}
          </div>
        ) : null}

        <div className="grid grid-cols-1 gap-2.5 rounded-lg border bg-muted/30 px-3 py-2.5 sm:grid-cols-2">
          {parentInfo ? (
            <div className="min-w-0">
              <div className="text-[11px] text-muted-foreground">{parentInfo.label}</div>
              <div className="mt-0.5">
                <ParentEntityLinkCell
                  id={parentInfo.id}
                  slug={parentInfo.slug}
                  name={parentInfo.name}
                  icon={parentInfo.icon}
                  to={parentInfo.to}
                />
              </div>
            </div>
          ) : childModelsTo && modelCount !== null ? (
            <div className="min-w-0">
              <div className="text-[11px] text-muted-foreground">
                {resource === "providers"
                  ? t("catalog.columns.models")
                  : t("catalog.columns.callModels")}
              </div>
              <div className="mt-0.5">
                <Button
                  variant="ghost"
                  size="sm"
                  className="-ms-2 h-7 gap-1.5 px-2 text-xs font-medium text-primary hover:bg-muted/80"
                  asChild
                >
                  <Link to={childModelsTo}>
                    <Boxes className="size-3.5" />
                    <span>{t("catalog.modelCount", { count: modelCount })}</span>
                  </Link>
                </Button>
              </div>
            </div>
          ) : null}

          <div className={cn("min-w-0", !parentInfo && !childModelsTo && "sm:col-span-2")}>
            <div className="text-[11px] text-muted-foreground">{t("catalog.columns.scripts")}</div>
            <div className="mt-1">
              <ScriptChainSummary
                scriptCount={item.scriptCount}
                scriptsSummary={item.scriptsSummary}
                derivedHooks={item.derivedHooks}
                editScriptsTo={editScriptsTo}
              />
            </div>
          </div>
        </div>

        {item.derivedTags.length > 0 ? <TagsCell tags={item.derivedTags} /> : null}
      </CardContent>

      <CardFooter className="flex items-center justify-between gap-2 border-t px-4 pt-3 pb-0">
        <AvailabilityAction item={item} busy={isBusy} toggle={onToggleEnabled} footer />

        <Button variant="outline" size="sm" className="h-7 px-2.5 text-xs" asChild>
          <Link state="catalog-row" to={editTo}>
            <Pencil className="size-3.5" />
            <span>{t("common.edit")}</span>
          </Link>
        </Button>
      </CardFooter>
    </Card>
  );
}
