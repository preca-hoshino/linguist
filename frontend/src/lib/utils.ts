import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs));
}

export const CLOSE_BUTTON_CLASS =
  "inline-flex size-10 shrink-0 items-center justify-center rounded-lg bg-muted/40 text-muted-foreground transition-colors hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring";

export function formatDateTime(iso: string, locale: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat(locale, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
    hour12: false,
  }).format(date);
}

export function formatShortDateTime(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const min = String(d.getMinutes()).padStart(2, "0");
  const sec = String(d.getSeconds()).padStart(2, "0");
  return `${mm}-${dd} ${hh}:${min}:${sec}`;
}

/**
 * Generates page numbers for pagination with ellipsis.
 */
export function getPageNumbers(currentPage: number, totalPages: number): (number | "...")[] {
  const pageNumbers: (number | "...")[] = [];
  const maxVisiblePages = 5;

  if (totalPages <= maxVisiblePages) {
    for (let i = 1; i <= totalPages; i += 1) {
      pageNumbers.push(i);
    }
    return pageNumbers;
  }

  pageNumbers.push(1);

  if (currentPage <= 3) {
    for (let i = 2; i <= 4; i += 1) {
      pageNumbers.push(i);
    }
    pageNumbers.push("...", totalPages);
  } else if (currentPage >= totalPages - 2) {
    pageNumbers.push("...");
    for (let i = totalPages - 3; i <= totalPages; i += 1) {
      pageNumbers.push(i);
    }
  } else {
    pageNumbers.push("...");
    for (let i = currentPage - 1; i <= currentPage + 1; i += 1) {
      pageNumbers.push(i);
    }
    pageNumbers.push("...", totalPages);
  }

  return pageNumbers;
}
