import { Loader2, Timer } from "lucide-react";
import { useAutoUploads } from "@/hooks/useAutoUpload";
import { formatCountdown } from "@/lib/autoUpload";

interface AutoUploadNoticeProps {
  videoId: string;
  /** Stop the countdown and open the review (on a card). */
  onReviewFirst?: () => void;
  className?: string;
}

/** A new recording's automatic upload: the countdown with Cancel and
 * Review first, the start, or why it waits. Nothing otherwise. */
export function AutoUploadNotice({ videoId, onReviewFirst, className = "" }: AutoUploadNoticeProps) {
  const auto = useAutoUploads();
  const state = auto.state(videoId);
  const button = "pointer-events-auto px-2 py-0.5 text-xs rounded-md bg-secondary text-secondary-foreground hover:bg-secondary/80 transition-colors";

  if (state.kind === "counting") {
    return (
      <div role="status" className={`flex items-center gap-2 flex-wrap p-2 text-xs rounded-lg bg-primary/10 text-primary ${className}`}>
        <Timer className="w-4 h-4 shrink-0" />
        <span>
          Uploading to YouTube automatically in <span className="font-mono">{formatCountdown(state.seconds)}</span>
        </span>
        <button
          type="button"
          className={button}
          onClick={(e) => {
            e.stopPropagation();
            auto.cancel(videoId);
          }}
        >
          Cancel
        </button>
        {onReviewFirst && (
          <button
            type="button"
            className={button}
            onClick={(e) => {
              e.stopPropagation();
              auto.cancel(videoId);
              onReviewFirst();
            }}
          >
            Review first
          </button>
        )}
      </div>
    );
  }
  if (state.kind === "due" || state.kind === "starting") {
    return (
      <div role="status" className={`flex items-center gap-2 p-2 text-xs rounded-lg bg-primary/10 text-primary ${className}`}>
        <Loader2 className="w-4 h-4 animate-spin shrink-0" />
        Starting the automatic upload…
      </div>
    );
  }
  if (state.kind === "waiting") {
    return <p className={`text-xs text-muted-foreground ${className}`}>{state.reason}</p>;
  }
  return null;
}
