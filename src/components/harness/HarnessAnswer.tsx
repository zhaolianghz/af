import Markdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import "./HarnessAnswer.css";

const components: Components = {
  a: ({ href, children }) => href && /^https?:\/\//i.test(href)
    ? <a href={href} target="_blank" rel="noopener noreferrer">{children}</a>
    : <>{children}</>,
  img: ({ alt }) => <>{alt}</>,
  table: ({ children }) => (
    <div className="overflow-x-auto"><table>{children}</table></div>
  ),
};

export function HarnessAnswer({ content }: { content: string }) {
  return (
    <div className="harness-answer leading-relaxed text-slate-200">
      <Markdown remarkPlugins={[remarkGfm]} components={components} skipHtml>{content}</Markdown>
    </div>
  );
}
