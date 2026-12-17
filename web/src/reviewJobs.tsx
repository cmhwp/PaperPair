import {
	useCallback,
	useEffect,
	useEffectEvent,
	useRef,
	useState,
} from "react";
import { api, type Job, type Sentence } from "./protocol";
import type { Pick } from "./reading";

type ReviewJob = {
	sid: string;
	id: string;
	pick: Pick;
	row: Sentence;
	action: string;
	progress: string;
};
type ReviewResult = { proposalId?: string; explanationId?: string; explanation?: string };

export function useReviewJobs(
	refresh: () => Promise<void>,
	report: (message: string) => void,
) {
	const queue = useRef(new Map<string, ReviewJob>());
	const [active, setActive] = useState<ReviewJob[]>([]);
	const [finished, setFinished] = useState<Record<string, ReviewResult>>({});
	const start = useCallback(
		(sid: string, jobId: string, pick: Pick, row: Sentence, action: string) => {
			const jobs = queue.current;
			if ([...jobs.values()].some((job) => job.id === jobId)) return;
			// A second submission can finish starting after the inspector remounts.
			if (jobs.has(sid)) {
				void api("cancel", { jobId }).catch((e) => report(String(e)));
				return;
			}
			jobs.set(sid, { sid, id: jobId, pick, row, action, progress: "" });
			setActive([...jobs.values()]);
		},
		[report],
	);

	const onError = useEffectEvent(report);
	const reload = useEffectEvent(() =>
		refresh().catch((e) => report(String(e))),
	);
	const running = active.length > 0;
	useEffect(() => {
		if (!running) return;
		const jobs = queue.current;
		let disposed = false;
		let timer: ReturnType<typeof setTimeout>;
		async function poll() {
			let changed = false;
			let saved = false;
			let delay = 180;
			// Snapshot one round. Starting another job never restarts an in-flight poll.
			for (const task of [...jobs.values()]) {
				let result: Job;
				try {
					result = await api<Job>("job", { jobId: task.id });
				} catch (e) {
					if (e instanceof TypeError) {
						delay = 1500;
						result = {
							status: "running",
							diagnostic: "宿主连接中断，正在重试…",
						};
					} else result = { status: "failed", error: String(e) };
				}
				if (disposed) return;
				const { sid, row } = task;
				if (result.status === "running") {
					const progress = result.text || result.diagnostic || "";
					if (progress !== task.progress) {
						jobs.set(sid, { ...task, progress });
						changed = true;
					}
					continue;
				}
				jobs.delete(sid);
				changed = true;
				if (result.status === "cancelled") continue;
				if (
					result.status !== "ready" ||
					!(result.proposal || result.explanation)
				) {
					onError(
						`${row.fileId} · 第 ${row.lineStart} 行　${result.error || "审读未返回有效结果"}`,
					);
					continue;
				}
				const update = result.proposal
					? { proposalId: result.proposal.id }
					: { explanationId: result.explanation!.id, explanation: result.explanation!.explanationZh };
				setFinished((prev) => ({
					...prev,
					[sid]: { ...prev[sid], ...update },
				}));
				saved = true;
			}
			if (changed) setActive([...jobs.values()]);
			if (jobs.size) timer = setTimeout(poll, delay);
			if (saved) void reload();
		}
		void poll();
		return () => {
			disposed = true;
			clearTimeout(timer);
		};
	}, [running]);
	return { start, active, finished };
}
