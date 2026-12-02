import { useState } from 'react';

interface WhiskersCardProps {
  dueCount: number;
  overdueCount: number;
  reviewCount: number;
  onOpenReview: () => void;
}

type Pose = 'sit' | 'sleep' | 'walk' | 'groom' | 'stretch' | 'play';

const IDLE_POSES: Pose[] = ['sit', 'groom', 'play', 'stretch'];
const POKE_LINES = ['Mrow!', 'Purr~', 'Meow?', '*tail flick*', 'Pets pls'];

/** Whiskers, the cat tile. */
export function WhiskersCard({
  dueCount,
  overdueCount,
  reviewCount,
  onOpenReview,
}: WhiskersCardProps) {
  const [idleIdx, setIdleIdx] = useState(0);
  const [poked, setPoked] = useState(false);
  const [bubble, setBubble] = useState<string | null>(null);

  const pose: Pose =
    overdueCount > 0
      ? 'walk'
      : dueCount === 0
        ? 'sleep'
        : IDLE_POSES[idleIdx % IDLE_POSES.length];

  const handlePoke = () => {
    setPoked(false);
    requestAnimationFrame(() => setPoked(true));
    if (dueCount > 0 && overdueCount === 0) {
      setIdleIdx((i) => (i + 1) % IDLE_POSES.length);
    }
    const line =
      overdueCount > 0
        ? 'Too much overdue!'
        : dueCount === 0
          ? '...zzz'
          : POKE_LINES[Math.floor(Math.random() * POKE_LINES.length)];
    setBubble(line);
    window.setTimeout(() => setPoked(false), 600);
    window.setTimeout(() => setBubble((b) => (b === line ? null : b)), 1800);
  };

  const parts: string[] = [];
  if (overdueCount > 0) parts.push(`${overdueCount} overdue`);
  if (dueCount > 0) parts.push(`${dueCount} due today`);
  const status =
    parts.length > 0
      ? parts.join(' · ')
      : pose === 'sleep'
        ? 'All clear · napping'
        : 'On track today';

  // Calico coat colors for Whiskers.
  const P = {
    line: '#22344a',
    base: '#ffffff',
    patchA: '#f2a65a',
    patchB: '#3b4656',
    inner: '#f7b8c4',
    nose: '#f08aa0',
    iris: '#f2b705',
    cheek: '#ffb3c1',
    belly: '#f4f7fb',
    tip: '#3b4656',
  };

  return (
    <div className="card whiskers-card">
      <div className="cat-stage" onClick={handlePoke} title="Click Whiskers">
        {bubble && <div className="cat-bubble">{bubble}</div>}

        {pose === 'sleep' ? (
          <svg
            className={`cat-svg cat-pose-sleep ${poked ? 'cat-poked' : ''}`}
            viewBox="0 0 170 130"
            xmlns="http://www.w3.org/2000/svg"
          >
            <g className="cat-body-grp">
              <path
                className="cat-tail"
                d="M136,112 C154,108 156,88 142,84"
                fill="none"
                stroke={P.tip}
                strokeWidth="9"
                strokeLinecap="round"
              />
              <path
                d="M85,70 C126,70 146,88 146,104 C146,118 124,124 85,124 C46,124 24,118 24,104 C24,88 44,70 85,70 Z"
                fill={P.base}
                stroke={P.line}
                strokeWidth="2"
                strokeLinejoin="round"
              />
              <path
                d="M96,72 C116,72 132,80 138,94 C124,96 108,90 96,72 Z"
                fill={P.patchA}
              />
              <path
                d="M118,108 C128,106 136,108 142,112 C134,118 124,118 118,108 Z"
                fill={P.patchB}
              />
              <path
                d="M34,76 Q30,58 42,58 Q48,62 52,70 Z"
                fill={P.patchB}
                stroke={P.line}
                strokeWidth="2"
                strokeLinejoin="round"
              />
              <path d="M37,72 Q36,62 42,62 Q46,65 48,70 Z" fill={P.inner} />
              <path
                d="M70,74 Q74,58 64,58 Q58,62 56,70 Z"
                fill={P.patchA}
                stroke={P.line}
                strokeWidth="2"
                strokeLinejoin="round"
              />
              <path
                d="M53,68 C68,68 78,78 78,92 C78,104 66,110 53,110 C40,110 28,104 28,92 C28,78 38,68 53,68 Z"
                fill={P.base}
                stroke={P.line}
                strokeWidth="2"
                strokeLinejoin="round"
              />
              <path
                d="M33,80 C38,72 46,69 52,70 C48,78 42,84 31,88 Z"
                fill={P.patchB}
              />
              <ellipse cx="53" cy="99" rx="11" ry="7" fill={P.belly} />
              <g className="cat-eyes">
                <path
                  d="M40,90 q5,4 10,0 M56,90 q5,4 10,0"
                  fill="none"
                  stroke={P.line}
                  strokeWidth="2"
                  strokeLinecap="round"
                />
              </g>
              <path
                d="M50.5,96 Q53,94.5 55.5,96 Q55,98.5 53,99.5 Q51,98.5 50.5,96 Z"
                fill={P.nose}
              />
              <ellipse cx="38" cy="97" rx="4.5" ry="2.5" fill={P.cheek} opacity="0.7" />
              <ellipse cx="68" cy="97" rx="4.5" ry="2.5" fill={P.cheek} opacity="0.7" />
              <path
                d="M100,118 C108,112 118,112 124,118"
                fill="none"
                stroke={P.line}
                strokeWidth="1.2"
                strokeLinecap="round"
                opacity="0.5"
              />
            </g>
            <text className="cat-zzz z1" x="128" y="55" fontSize="14" fill="var(--muted)" fontWeight="bold">
              z
            </text>
            <text className="cat-zzz z2" x="140" y="44" fontSize="11" fill="var(--muted)" fontWeight="bold">
              z
            </text>
            <text className="cat-zzz z3" x="150" y="35" fontSize="9" fill="var(--muted)" fontWeight="bold">
              z
            </text>
          </svg>
        ) : (
          <svg
            className={`cat-svg cat-pose-${pose} ${poked ? 'cat-poked' : ''}`}
            viewBox="0 0 170 140"
            xmlns="http://www.w3.org/2000/svg"
          >
            <g className="cat-body-grp">
              <g className="cat-tail">
                <path
                  d="M114,110 C138,112 152,98 148,76 C146,66 140,62 134,66"
                  fill="none"
                  stroke={P.line}
                  strokeWidth="14"
                  strokeLinecap="round"
                />
                <path
                  d="M114,110 C138,112 152,98 148,76 C146,66 140,62 134,66"
                  fill="none"
                  stroke={P.tip}
                  strokeWidth="10"
                  strokeLinecap="round"
                />
              </g>
              <g className="paw-bl">
                <ellipse cx="58" cy="121" rx="8.5" ry="6.5" fill={P.base} stroke={P.line} strokeWidth="2" />
              </g>
              <g className="paw-br">
                <ellipse cx="112" cy="121" rx="8.5" ry="6.5" fill={P.base} stroke={P.line} strokeWidth="2" />
              </g>
              <path
                d="M85,74 C110,74 124,90 124,106 C124,118 108,124 85,124 C62,124 46,118 46,106 C46,90 60,74 85,74 Z"
                fill={P.base}
                stroke={P.line}
                strokeWidth="2"
                strokeLinejoin="round"
              />
              <path d="M52,100 C54,88 64,82 72,84 C70,96 66,106 52,112 Z" fill={P.patchA} />
              <path d="M118,98 C116,90 110,86 104,87 C108,96 110,102 119,107 Z" fill={P.patchB} />
              <path
                d="M85,86 C95,86 100,96 99,108 C97,116 92,118 85,118 C78,118 73,116 71,108 C70,96 75,86 85,86 Z"
                fill={P.belly}
              />
              <g className="paw-l">
                <ellipse cx="75" cy="125" rx="8.5" ry="6.5" fill={P.base} stroke={P.line} strokeWidth="2" />
              </g>
              <g className="paw-r">
                <ellipse cx="95" cy="125" rx="8.5" ry="6.5" fill={P.base} stroke={P.line} strokeWidth="2" />
              </g>

              <g className="cat-head-grp">
                <path
                  d="M55,44 Q50,18 60,14 Q70,18 77,30 Z"
                  fill={P.patchB}
                  stroke={P.line}
                  strokeWidth="2"
                  strokeLinejoin="round"
                />
                <path d="M58,38 Q56,22 61,20 Q67,24 71,31 Z" fill={P.inner} />
                <path
                  d="M115,44 Q120,18 110,14 Q100,18 93,30 Z"
                  fill={P.patchA}
                  stroke={P.line}
                  strokeWidth="2"
                  strokeLinejoin="round"
                />
                <path d="M112,38 Q114,22 109,20 Q103,24 99,31 Z" fill={P.inner} />
                <path
                  d="M85,24 C108,24 122,38 122,57 C122,77 106,90 85,90 C64,90 48,77 48,57 C48,38 62,24 85,24 Z"
                  fill={P.base}
                  stroke={P.line}
                  strokeWidth="2"
                  strokeLinejoin="round"
                />
                <path
                  d="M60,33 C66,27 74,25 80,26 C76,34 70,44 58,50 C55,44 56,38 60,33 Z"
                  fill={P.patchB}
                />
                <path
                  d="M110,34 C104,28 98,26 93,26 C97,31 101,38 112,44 Z"
                  fill={P.patchA}
                />
                <ellipse cx="85" cy="76" rx="14" ry="9" fill={P.belly} />
                <ellipse cx="62" cy="72" rx="6" ry="3.5" fill={P.cheek} opacity="0.7" />
                <ellipse cx="108" cy="72" rx="6" ry="3.5" fill={P.cheek} opacity="0.7" />
                <g className="cat-eyes">
                  <ellipse cx="71" cy="60" rx="6.5" ry="8" fill={P.iris} />
                  <ellipse cx="71" cy="61" rx="3.2" ry="6" fill={P.line} />
                  <circle cx="73" cy="56.5" r="2.1" fill="#fff" />
                  <ellipse cx="99" cy="60" rx="6.5" ry="8" fill={P.iris} />
                  <ellipse cx="99" cy="61" rx="3.2" ry="6" fill={P.line} />
                  <circle cx="101" cy="56.5" r="2.1" fill="#fff" />
                </g>
                <path
                  d="M81.5,71 Q85,69 88.5,71 Q88,74.5 85,76 Q82,74.5 81.5,71 Z"
                  fill={P.nose}
                />
                <g className="cat-mouth-normal">
                  <path
                    d="M85,76 Q82,81 77.5,79 M85,76 Q88,81 92.5,79"
                    fill="none"
                    stroke={P.line}
                    strokeWidth="1.2"
                    strokeLinecap="round"
                  />
                </g>
                <ellipse className="cat-mouth-open" cx="85" cy="81" rx="5" ry="3.5" fill="#7a2f3a" opacity="0" />
                <path
                  d="M66,74 L40,69 M66,78 L39,79 M67,82 L42,88 M104,74 L130,69 M104,78 L131,79 M103,82 L128,88"
                  fill="none"
                  stroke={P.line}
                  strokeWidth="0.9"
                  strokeLinecap="round"
                  opacity="0.55"
                />
              </g>
            </g>
            {pose === 'play' && (
              <g className="cat-yarn">
                <circle cx="34" cy="124" r="9" fill={P.nose} stroke={P.line} strokeWidth="2" />
                <path d="M27,119 Q34,124 30,131 M40,118 Q34,124 41,130" fill="none" stroke="#fff" strokeWidth="1.2" opacity="0.8" />
                <path d="M25,128 Q12,134 6,128" fill="none" stroke={P.nose} strokeWidth="1.5" />
              </g>
            )}
          </svg>
        )}
      </div>

      <div style={{ minWidth: 0, flex: 1 }}>
        <div style={{ fontWeight: 700, fontSize: 13 }}>Whiskers</div>
        <div
          style={{
            fontSize: 12,
            color: 'var(--muted)',
            whiteSpace: 'nowrap',
            overflow: 'hidden',
            textOverflow: 'ellipsis',
          }}
        >
          {status}
        </div>
        {reviewCount > 0 && (
          <button
            className="btn-ghost"
            onClick={onOpenReview}
            style={{
              padding: '2px 0',
              fontSize: 12,
              fontWeight: 600,
              color: 'var(--warn)',
              cursor: 'pointer',
              marginTop: 2,
            }}
          >
            {reviewCount} to review →
          </button>
        )}
      </div>
    </div>
  );
}
