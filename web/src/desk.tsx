import {
	type ReactNode,
	useLayoutEffect,
	useRef,
	useSyncExternalStore,
} from "react";
import { Group, Panel, Separator, usePanelRef } from "react-resizable-panels";
import "./desk.css";

function subscribeWidth(notify: () => void) {
	window.addEventListener("resize", notify);
	return () => window.removeEventListener("resize", notify);
}

const viewportWidth = () => window.innerWidth;
const dividerWidth = 6;

type DeskProps = {
	hidden: boolean;
	collapsed: boolean;
	children: [ReactNode, ReactNode];
};

export function Desk({ hidden, collapsed, children }: DeskProps) {
	const width = useSyncExternalStore(subscribeWidth, viewportWidth);
	const profile = width <= 650 ? "stacked" : width <= 940 ? "narrow" : "wide";
	const stacked = profile === "stacked";
	const foldedSize = stacked ? 42 : 48;
	const defaultSize = stacked
		? "48%"
		: profile === "narrow"
			? 320
			: Math.round(Math.min(440, Math.max(380, width * 0.3)));
	const group = useRef<HTMLDivElement>(null);
	const rail = usePanelRef();
	// Keep user preferences separate for each layout during this session.
	// An automatic resize (e.g. after a tab switch) must not replace them.
	const preferred = useRef<Partial<Record<typeof profile, string | number>>>(
		{},
	);

	useLayoutEffect(() => {
		if (!width || !group.current?.clientHeight || hidden || collapsed) return;
		rail.current?.resize(preferred.current[profile] ?? defaultSize);
	}, [hidden, collapsed, defaultSize, profile, rail, width]);

	return (
		<main
			hidden={hidden}
			className={`desk split-desk${collapsed ? " folded" : ""}`}
		>
			<Group
				elementRef={group}
				orientation={stacked ? "vertical" : "horizontal"}
				disabled={hidden || collapsed}
				resizeTargetMinimumSize={{ coarse: 22, fine: 10 }}
				onLayoutChanged={({ assistant }, { isUserInteraction }) => {
					if (!isUserInteraction || !group.current || collapsed || hidden)
						return;
					preferred.current[profile] = stacked
						? `${assistant}%`
						: Math.round(
								((group.current.clientWidth - dividerWidth) * assistant) / 100,
							);
				}}
			>
				<Panel id="manuscript" className="desk-pane">
					{children[0]}
				</Panel>
				<Separator
					id="desk-divider"
					className="desk-divider"
					aria-label="调整 AI 工作台大小"
					title="拖动或按方向键调整大小，双击恢复默认"
					style={{ flexBasis: collapsed ? 1 : dividerWidth }}
					disabled={collapsed}
					disableDoubleClick
					onDoubleClick={() => {
						if (collapsed) return;
						delete preferred.current[profile];
						rail.current?.resize(defaultSize);
					}}
				/>
				<Panel
					id="assistant"
					className="desk-pane"
					panelRef={rail}
					defaultSize={collapsed ? foldedSize : defaultSize}
					minSize={
						collapsed
							? foldedSize
							: stacked
								? "32%"
								: profile === "wide"
									? 360
									: 320
					}
					maxSize={
						collapsed
							? foldedSize
							: stacked
								? "68%"
								: Math.min(540, (width - dividerWidth) / 2)
					}
				>
					{children[1]}
				</Panel>
			</Group>
		</main>
	);
}
