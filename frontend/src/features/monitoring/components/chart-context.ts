import { createContext, useContext } from "react";

interface ChartCardContextValue {
  isExpanded: boolean;
}

export const ChartCardContext = createContext<ChartCardContextValue>({ isExpanded: false });

export function useChartExpanded(): boolean {
  return useContext(ChartCardContext).isExpanded;
}
