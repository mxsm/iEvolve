import { useId, useLayoutEffect, useRef, type ReactNode } from 'react';
import './section-frame.css';

type Props = {
  page: string;
  title: string;
  action?: ReactNode;
  navigation: ReactNode;
  aside?: ReactNode;
  children: ReactNode;
};

export function SectionFrame({ page, title, action, navigation, aside, children }: Props) {
  const heading = useId();
  const scroll = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => { if (scroll.current) scroll.current.scrollTop = 0; }, [page]);
  return <div ref={scroll} className="section-window scroll">
    <div className="section-wrap">
      <section aria-labelledby={heading}>
        <div className="section-heading">
          <h1 id={heading}>{title}</h1>
          {action}
        </div>
        <div className="section-links">{navigation}{aside}</div>
      </section>
      {children}
    </div>
  </div>;
}
