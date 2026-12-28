import { EntityDisplay } from "@/components/entity-display";
import { CatalogEntityCell, ParentEntityLinkCell } from "@/features/catalog/components/catalog-cells";

interface LogEntityProps {
  id: string;
  slug: string;
  name: string;
  icon: string;
  to?: string;
  parent?: boolean;
}

export function LogEntity({ to, parent, ...entity }: LogEntityProps) {
  if (!to) {
    return <EntityDisplay {...entity} size={parent ? 18 : 24} subtitle={parent ? undefined : entity.slug || entity.id} />;
  }
  return parent ? <ParentEntityLinkCell {...entity} to={to} /> : <CatalogEntityCell {...entity} detailTo={to} />;
}
