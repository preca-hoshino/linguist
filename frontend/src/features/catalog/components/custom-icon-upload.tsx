import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ImagePlus } from "lucide-react";
import { useAuth } from "@/context/auth-provider";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

interface CustomIconUploadProps {
  onSaved: (slug: string) => void;
  onCancel: () => void;
}

const ID_PATTERN = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;

async function compressImage(file: File): Promise<Blob> {
  if (!["image/png", "image/jpeg", "image/webp"].includes(file.type) || file.size > 5 * 1024 * 1024) {
    throw new Error("invalid-image");
  }
  const image = await createImageBitmap(file);
  try {
    const scale = Math.min(1, 128 / image.width, 128 / image.height);
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(image.width * scale));
    canvas.height = Math.max(1, Math.round(image.height * scale));
    const context = canvas.getContext("2d");
    if (!context) throw new Error("invalid-image");
    context.drawImage(image, 0, 0, canvas.width, canvas.height);
    const blob = await new Promise<Blob | null>((resolve) => { canvas.toBlob(resolve, "image/webp", 0.85); });
    if (!blob || blob.type !== "image/webp" || blob.size > 65_536) throw new Error("invalid-image");
    return blob;
  } finally {
    image.close();
  }
}

export function CustomIconUpload({ onSaved, onCancel }: CustomIconUploadProps) {
  const { t } = useTranslation();
  const { csrfToken } = useAuth();
  const fileRef = useRef<HTMLInputElement>(null);
  const [id, setId] = useState("");
  const [image, setImage] = useState<Blob | null>(null);
  const [preview, setPreview] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const fileSequence = useRef(0);

  useEffect(() => {
    if (!image) return;
    const url = URL.createObjectURL(image);
    setPreview(url);
    return () => { URL.revokeObjectURL(url); };
  }, [image]);

  async function chooseFile(file: File | undefined) {
    if (!file) return;
    const sequence = ++fileSequence.current;
    setError("");
    setImage(null);
    setPreview("");
    try {
      const compressed = await compressImage(file);
      if (sequence === fileSequence.current) setImage(compressed);
    } catch {
      if (sequence === fileSequence.current) setError(t("catalogExtras.iconPicker.uploadInvalid"));
    }
  }

  async function save() {
    if (!image || !ID_PATTERN.test(id) || id.length > 64 || busy) return;
    setBusy(true);
    setError("");
    try {
      const response = await fetch(`/api/v1/catalog/icons/custom/${encodeURIComponent(id)}`, {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "image/webp", "X-CSRF-Token": csrfToken },
        body: image,
      });
      if (response.status === 409) {
        setError(t("catalogExtras.iconPicker.uploadExists"));
      } else if (!response.ok) {
        setError(t("catalogExtras.iconPicker.uploadFailed"));
      } else {
        onSaved(`custom:${id}`);
      }
    } catch {
      setError(t("catalogExtras.iconPicker.uploadFailed"));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex h-[340px] flex-col gap-4 overflow-y-auto p-5" onKeyDown={(event) => { event.stopPropagation(); }}>
      <div>
        <h3 className="text-sm font-semibold">{t("catalogExtras.iconPicker.uploadTitle")}</h3>
        <p className="mt-1 text-xs text-muted-foreground">{t("catalogExtras.iconPicker.uploadHint")}</p>
      </div>
      <div className="flex items-center gap-3">
        <div className="flex size-16 shrink-0 items-center justify-center rounded-lg border bg-muted/30">
          {preview ? <img src={preview} alt="" className="size-12 object-contain" /> : <ImagePlus className="size-5 text-muted-foreground" />}
        </div>
        <input ref={fileRef} type="file" accept="image/png,image/jpeg,image/webp" className="sr-only" onChange={(event) => { void chooseFile(event.target.files?.[0]); event.target.value = ""; }} />
        <Button type="button" variant="outline" size="sm" onClick={() => { fileRef.current?.click(); }} disabled={busy}>
          {t("catalogExtras.iconPicker.chooseImage")}
        </Button>
      </div>
      <label className="space-y-1.5 text-xs font-medium">
        <span>{t("catalogExtras.iconPicker.uploadId")}</span>
        <Input value={id} onChange={(event) => { setId(event.target.value.toLowerCase()); }} placeholder="my-provider" maxLength={64} disabled={busy} />
        <span className="mono block text-muted-foreground">custom:{id || "my-provider"}</span>
      </label>
      {error ? <p role="alert" className="text-xs text-destructive">{error}</p> : null}
      <div className="mt-auto flex justify-end gap-2">
        <Button type="button" size="sm" variant="outline" disabled={busy} onClick={onCancel}>{t("common.cancel")}</Button>
        <Button type="button" size="sm" disabled={busy || !image || !ID_PATTERN.test(id)} onClick={() => { void save(); }}>{t("common.save")}</Button>
      </div>
    </div>
  );
}
