import { defineConfig } from "vite";

export default defineConfig({
	build: {
		assetsInlineLimit: 0,
		rollupOptions: {
			onwarn(warning, warn) {
				// These packages also target React Server Components. PaperPair is client-only.
				if (
					warning.code === "MODULE_LEVEL_DIRECTIVE" &&
					warning.message.includes('"use client"') &&
					warning.id?.includes("node_modules/")
				)
					return;
				warn(warning);
			},
			output: {
				manualChunks(id) {
					if (id.includes("node_modules/katex/")) return "katex";
					if (/node_modules\/(react|react-dom|scheduler)\//.test(id))
						return "react";
					if (id.includes("node_modules/@base-ui/")) return "base-ui";
					if (
						/node_modules\/(framer-motion|motion|motion-dom|motion-utils)\//.test(
							id,
						)
					)
						return "motion";
				},
			},
		},
	},
});
