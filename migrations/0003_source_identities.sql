CREATE UNIQUE INDEX source_peer_ip ON sources ((profile->>'peer_ip'))
    WHERE profile->>'peer_ip' IS NOT NULL;
CREATE UNIQUE INDEX source_certificate ON sources ((profile->>'certificate_sha256'))
    WHERE profile->>'certificate_sha256' IS NOT NULL;
