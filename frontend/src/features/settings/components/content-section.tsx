import { cn } from "@/lib/utils";
import { Separator } from "@/components/ui/separator";

interface ContentSectionProps {
  title: string;
  desc?: string;
  wide?: boolean;
  children: React.ReactNode;
}

export function ContentSection({ title, desc, wide = false, children }: ContentSectionProps) {
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex-none">
        <h3 className="text-lg font-medium">{title}</h3>
        {desc ? <p className="text-sm text-muted-foreground">{desc}</p> : null}
      </div>
      <Separator className="my-4 flex-none" />
      <div className="no-scrollbar relative min-h-0 flex-1 w-full overflow-y-auto pe-4 pb-12">
        <div className={cn(wide ? "max-w-5xl" : "lg:max-w-2xl")}>{children}</div>
      </div>
    </div>
  );
}
