import type { ReactNode } from "react";
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "@/components/ui/card";

interface DailySplitCardProps {
  leftTitle: string;
  leftDescription: string;
  leftActions?: ReactNode;
  leftContent: ReactNode;
  rightTitle: string;
  rightDescription: string;
  rightActions?: ReactNode;
  rightContent: ReactNode;
}

/** Unified single-card container combining a left trend chart and a right distribution breakdown. */
export function DailySplitCard({
  leftTitle,
  leftDescription,
  leftActions,
  leftContent,
  rightTitle,
  rightDescription,
  rightActions,
  rightContent,
}: DailySplitCardProps) {
  return (
    <Card className="overflow-hidden py-0">
      <div className="grid lg:grid-cols-7">
        <section className="flex min-w-0 flex-col gap-4 border-b border-border/70 py-5 lg:col-span-4 lg:border-e lg:border-b-0">
          <CardHeader className="flex flex-row flex-wrap items-start justify-between gap-3 px-5 py-0">
            <div className="min-w-0 space-y-1">
              <CardTitle className="text-base font-semibold">{leftTitle}</CardTitle>
              <CardDescription className="text-xs">{leftDescription}</CardDescription>
            </div>
            {leftActions ? <div className="flex flex-wrap items-center gap-2">{leftActions}</div> : null}
          </CardHeader>
          <CardContent className="px-5 py-0">{leftContent}</CardContent>
        </section>

        <section className="flex min-w-0 flex-col gap-4 py-5 lg:col-span-3">
          <CardHeader className="flex flex-row items-start justify-between gap-2 px-5 py-0">
            <div className="min-w-0 space-y-1">
              <CardTitle className="text-base font-semibold">{rightTitle}</CardTitle>
              <CardDescription className="text-xs">{rightDescription}</CardDescription>
            </div>
            {rightActions ? <div className="flex shrink-0 items-center gap-2">{rightActions}</div> : null}
          </CardHeader>
          <CardContent className="px-5 py-0">{rightContent}</CardContent>
        </section>
      </div>
    </Card>
  );
}
